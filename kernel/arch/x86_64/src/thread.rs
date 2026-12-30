//! Kernel threads: creation, switching and waiting.

use crate::process::Process;
use crate::stack::Stack;
use crate::sync::{self, InterruptLock, InterruptsOff};
use crate::{cpu, gdt, interrupts, paging};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::ptr;
use ynot_abi::ExitStatus;
use ynot_kernel_core::name::Name;
use ynot_kernel_core::scheduler::{Scheduler, ThreadId};

/// What a new thread does first.
enum Entry {
    Kernel(Box<dyn FnOnce() + Send>),
    User(UserStart),
}

/// Initial state of a program.
pub struct UserStart {
    pub entry: u64,
    pub stack: u64,
    pub argument: u64,
}

struct Thread {
    name: Name,
    /// Saved stack pointer. Meaningful only while the thread is not running.
    stack_pointer: u64,
    entry: Option<Entry>,
    /// `None` for the boot thread, which uses the stack in the kernel image.
    stack: Option<Stack>,
    /// `None` for kernel threads, which use the kernel's own page tables.
    process: Option<Arc<Process>>,
}

struct Threads {
    policy: Scheduler,
    /// Boxed, so that `stack_pointer` stays put while the map changes.
    table: BTreeMap<ThreadId, Box<Thread>>,
    /// Exited threads whose stacks have not been released yet.
    exited: Vec<ThreadId>,
    reaper: ThreadId,
}

static THREADS: InterruptLock<Option<Threads>> = InterruptLock::new(None);

fn with_threads<T>(work: impl FnOnce(&mut Threads) -> T) -> T {
    work(THREADS.lock().as_mut().expect("threads not initialised"))
}

#[derive(Debug)]
pub struct OutOfMemory;

/// Saves the current context at `*save` and continues the one at `restore`.
///
/// Only registers that the calling convention requires a function to preserve
/// need saving: the compiler has already saved the rest. The kernel is built
/// without floating point or vector instructions, so there is no other state.
#[unsafe(naked)]
unsafe extern "C" fn switch_stacks(save: *mut u64, restore: u64) {
    naked_asm!(
        "push rbp",
        "push rbx",
        "push r12",
        "push r13",
        "push r14",
        "push r15",
        "mov [rdi], rsp",
        "mov rsp, rsi",
        "pop r15",
        "pop r14",
        "pop r13",
        "pop r12",
        "pop rbx",
        "pop rbp",
        "ret",
    )
}

fn kernel_name(name: &'static str) -> Name {
    Name::new(name.as_bytes()).expect("a valid name in the kernel's own code")
}

impl Thread {
    fn new(name: Name, entry: Option<Entry>) -> Result<Box<Self>, OutOfMemory> {
        let stack = Stack::new().ok_or(OutOfMemory)?;
        // What `switch_stacks` pops: six registers, then the return address.
        // One more word keeps the stack aligned as at an ordinary function
        // entry, and ends the call chain with a null return address.
        let frame = [0, 0, 0, 0, 0, 0, thread_start as *const () as u64, 0];
        let stack_pointer = stack.top() - size_of_val(&frame) as u64;
        // SAFETY: the top of a new stack is mapped, aligned and ours.
        unsafe { (stack_pointer as *mut [u64; 8]).write(frame) };
        Ok(Box::new(Self {
            name,
            stack_pointer,
            entry,
            stack: Some(stack),
            process: None,
        }))
    }
}

/// First code of every spawned thread. Interrupts are still masked by the
/// switch that got here.
extern "C" fn thread_start() -> ! {
    let entry = with_threads(|t| {
        let current = t.policy.current();
        t.table.get_mut(&current).and_then(|t| t.entry.take())
    });
    // SAFETY: threads exist only once handlers are in place.
    unsafe { cpu::enable_interrupts() };
    match entry {
        Some(Entry::Kernel(work)) => work(),
        Some(Entry::User(start)) => {
            exit_if_stopped();
            // SAFETY: `launch` gave this thread a process, whose tables are
            // loaded, and the switch set up the stack for coming back.
            unsafe { enter_user(start.entry, start.stack, start.argument) }
        }
        None => unreachable!("thread without an entry"),
    }
    exit()
}

/// Enters user mode for the first time. Every register is cleared except the
/// argument, so that no kernel data leaks to the program.
#[unsafe(naked)]
unsafe extern "C" fn enter_user(entry: u64, stack: u64, argument: u64) -> ! {
    naked_asm!(
        "push {user_data}",
        "push rsi",
        "push {flags}",
        "push {user_code}",
        "push rdi",
        "mov rdi, rdx",
        "xor eax, eax",
        "xor ebx, ebx",
        "xor ecx, ecx",
        "xor edx, edx",
        "xor esi, esi",
        "xor ebp, ebp",
        "xor r8d, r8d",
        "xor r9d, r9d",
        "xor r10d, r10d",
        "xor r11d, r11d",
        "xor r12d, r12d",
        "xor r13d, r13d",
        "xor r14d, r14d",
        "xor r15d, r15d",
        "iretq",
        user_data = const gdt::USER_DATA,
        user_code = const gdt::USER_CODE,
        // Interrupts on. Bit 1 is always set. No I/O privilege.
        flags = const 0x202,
    )
}

/// Lets the policy choose, and switches if it chose another thread.
fn switch() {
    let _interrupts = InterruptsOff::new();
    let contexts = with_threads(|t| {
        let previous = t.policy.current();
        let next = t.policy.switch();
        if next == previous {
            return None;
        }
        let thread = &t.table[&next];
        let restore = thread.stack_pointer;
        // The kernel's half is the same in every address space, so changing it
        // here affects nothing until user mode.
        let process = thread.process.as_ref();
        let root = process.map_or_else(paging::kernel_root, |p| p.space.root());
        // SAFETY: these are the tables and the stack of the thread about to
        // run, and interrupts are masked. An address space is released only
        // after its last thread has been switched away from for good.
        unsafe {
            if root != cpu::read_cr3() {
                cpu::write_cr3(root);
            }
            if let Some(stack) = &thread.stack {
                gdt::set_kernel_stack(stack.top());
            }
        }
        cpu::clear_data_segments();
        let previous = t.table.get_mut(&previous).expect("current thread exists");
        Some((ptr::from_mut(&mut previous.stack_pointer), restore))
    });
    if let Some((save, restore)) = contexts {
        // SAFETY: `restore` was saved by an earlier switch or built by
        // `Thread::new`. `save` stays valid because threads are boxed and an
        // exited one is removed only by another thread, which cannot run
        // before this switch completes: interrupts are masked and there is one
        // processor.
        unsafe { switch_stacks(save, restore) };
    }
}

/// Panics if the caller holds a lock: another thread could wait on it forever.
fn assert_may_block() {
    assert!(sync::preemption_allowed(), "blocking while holding a lock");
}

/// Turns the boot context into the first thread and creates the idle and reaper
/// threads.
///
/// # Safety
/// Must be called once, with paging, the heap and interrupts working.
pub unsafe fn init() -> Result<(), OutOfMemory> {
    let mut policy = Scheduler::new();
    let boot = Box::new(Thread {
        name: kernel_name("boot"),
        stack_pointer: 0,
        entry: None,
        stack: None,
        process: None,
    });
    let idle = Thread::new(
        kernel_name("idle"),
        Some(Entry::Kernel(Box::new(|| {
            loop {
                cpu::wait_for_interrupt();
            }
        }))),
    )?;
    let reaper = Thread::new(kernel_name("reaper"), Some(Entry::Kernel(Box::new(reap))))?;
    let reaper_id = policy.add();
    let table = BTreeMap::from([
        (policy.current(), boot),
        (policy.idle(), idle),
        (reaper_id, reaper),
    ]);
    *THREADS.lock() = Some(Threads {
        policy,
        table,
        exited: Vec::new(),
        reaper: reaper_id,
    });
    Ok(())
}

/// Releases exited threads. A thread cannot free the stack it is standing on.
fn reap() {
    loop {
        let thread = with_threads(|t| {
            let id = t.exited.pop()?;
            assert!(t.policy.remove(id), "reaping a live thread");
            t.table.remove(&id)
        });
        // Dropped here, after the lock is released.
        if thread.is_none() {
            block();
        }
    }
}

/// Lets one thread wait for a result that another produces once.
pub struct Completion<T>(InterruptLock<(Option<T>, Option<ThreadId>)>);

impl<T: Copy> Completion<T> {
    pub fn new() -> Self {
        Self(InterruptLock::new((None, None)))
    }

    pub fn finish(&self, result: T) {
        let waiter = {
            let mut state = self.0.lock();
            state.0 = Some(result);
            state.1.take()
        };
        if let Some(waiter) = waiter {
            wake(waiter);
        }
    }

    /// Whether the result is there. If not, `caller` is woken when it is.
    pub fn poll(&self, caller: ThreadId) -> bool {
        let mut state = self.0.lock();
        let ready = state.0.is_some();
        if !ready {
            state.1 = Some(caller);
        }
        ready
    }

    /// For kernel threads.
    pub fn wait(&self) -> T {
        self.wait_for_program()
            .expect("only programs can be stopped")
    }

    /// `None` if the running program is stopped first.
    pub fn wait_for_program(&self) -> Option<T> {
        loop {
            {
                let mut state = self.0.lock();
                if let Some(result) = state.0 {
                    return Some(result);
                }
                state.1 = Some(current());
            }
            // If the result arrives right here, the wake stays pending and this
            // returns at once.
            block_unless_stopped(None).ok()?;
        }
    }
}

/// Waits for a thread to finish. Dropping it lets the thread run on alone.
pub struct JoinHandle(Arc<Completion<()>>);

impl JoinHandle {
    pub fn join(self) {
        self.0.wait();
    }
}

/// Starts a thread. It runs when the scheduler first chooses it.
pub fn spawn(
    name: &'static str,
    work: impl FnOnce() + Send + 'static,
) -> Result<JoinHandle, OutOfMemory> {
    let finished = Arc::new(Completion::new());
    let signal = finished.clone();
    let entry = Entry::Kernel(Box::new(move || {
        work();
        signal.finish(());
    }));
    add(Thread::new(kernel_name(name), Some(entry))?);
    Ok(JoinHandle(finished))
}

fn add(thread: Box<Thread>) -> ThreadId {
    with_threads(|t| {
        let id = t.policy.add();
        t.table.insert(id, thread);
        // So that exiting never has to allocate.
        let missing = t.table.len() - t.exited.len();
        t.exited.reserve(missing);
        id
    })
}

/// A process thread that has everything it needs but has not been started.
pub struct Prepared(Box<Thread>);

pub fn prepare(name: Name) -> Result<Prepared, OutOfMemory> {
    Thread::new(name, None).map(Prepared)
}

impl Prepared {
    pub fn launch(mut self, process: Process, start: UserStart) -> ThreadId {
        self.0.entry = Some(Entry::User(start));
        self.0.process = Some(Arc::new(process));
        add(self.0)
    }
}

/// The process of the running thread. Must be dropped before [`exit`].
pub fn current_process() -> Option<Arc<Process>> {
    with_threads(|t| t.table.get(&t.policy.current())?.process.clone())
}

/// The running program has been stopped, and must get back to where it can end.
pub struct Stopped;

/// As [`block`], for waiting on behalf of a program. Stopping it wakes it, so
/// that this fails when called again. Returns by `deadline`, if there is one.
pub fn block_unless_stopped(deadline: Option<u64>) -> Result<(), Stopped> {
    if current_process().is_some_and(|process| process.is_stopping()) {
        return Err(Stopped);
    }
    // If it is stopped right here, the wake stays pending.
    match deadline {
        Some(deadline) => block_until(deadline),
        None => block(),
    }
    Ok(())
}

/// Ends the running thread if its program has been stopped. For the way to user
/// mode, where nothing on the stack needs dropping.
pub fn exit_if_stopped() {
    let Some(process) = current_process().filter(|p| p.is_stopping()) else {
        return;
    };
    // SAFETY: the caller holds nothing, as before running a system call.
    unsafe { cpu::enable_interrupts() };
    process.finish(ExitStatus::Stopped);
    drop(process);
    exit()
}

/// Ends the running thread. Nothing on its stack is dropped.
pub fn exit() -> ! {
    assert_may_block();
    let _interrupts = InterruptsOff::new();
    with_threads(|t| {
        t.policy.exit_current();
        t.exited.push(t.policy.current());
        t.policy.wake(t.reaper);
    });
    switch();
    unreachable!("an exited thread was resumed");
}

pub fn current() -> ThreadId {
    with_threads(|t| t.policy.current())
}

/// Lets other threads run. Does nothing before [`init`].
pub fn yield_now() {
    if THREADS.lock().is_some() {
        assert_may_block();
        switch();
    }
}

/// Waits until another thread calls [`wake`]. May return early, so callers must
/// check for what they are waiting for in a loop.
pub fn block() {
    assert_may_block();
    let _interrupts = InterruptsOff::new();
    if with_threads(|t| t.policy.block_current()) {
        switch();
    }
}

pub fn wake(id: ThreadId) {
    // Waking a thread that has gone is harmless: identifiers are not reused.
    with_threads(|t| t.policy.wake(id));
}

/// As [`block`], but returns by `deadline` at the latest, in ticks.
pub fn block_until(deadline: u64) {
    assert_may_block();
    let _interrupts = InterruptsOff::new();
    if with_threads(|t| t.policy.sleep_current(deadline)) {
        switch();
    }
}

/// Waits for at least `ticks` timer ticks.
pub fn sleep(ticks: u64) {
    assert_may_block();
    // The current tick is already partly over, so it does not count.
    let until = interrupts::ticks() + ticks + 1;
    while interrupts::ticks() < until {
        let _interrupts = InterruptsOff::new();
        if with_threads(|t| t.policy.sleep_current(until)) {
            switch();
        }
    }
}

/// Called by the timer interrupt, after it has been acknowledged.
pub fn on_tick(now: u64) {
    match THREADS.lock().as_mut() {
        Some(threads) => threads.policy.advance_clock(now),
        None => return,
    }
    preempt();
}

/// Lets another thread run, now or as soon as no lock is held. For interrupt
/// handlers, once the interrupt has been acknowledged.
pub fn preempt() {
    if sync::preemption_allowed() {
        switch();
    } else {
        sync::request_switch();
    }
}

/// Name of the running thread, for fault reports. `None` if there are no
/// threads yet, or if the fault happened inside the scheduler.
pub fn current_name() -> Option<Name> {
    let guard = THREADS.try_lock()?;
    let threads = guard.as_ref()?;
    Some(threads.table.get(&threads.policy.current())?.name)
}

/// The boot, idle and reaper threads, which never end.
pub const PERMANENT: usize = 3;

/// Number of threads, including the permanent ones.
pub fn count() -> usize {
    with_threads(|t| t.policy.len())
}
