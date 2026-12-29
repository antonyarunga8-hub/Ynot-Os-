//! Kernel threads: creation, switching and waiting.

use crate::stack::Stack;
use crate::sync::{self, InterruptLock, InterruptsOff};
use crate::{cpu, interrupts};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::arch::naked_asm;
use core::ptr;
use ynot_kernel_core::scheduler::{Scheduler, ThreadId};

type Entry = Box<dyn FnOnce() + Send>;

struct Thread {
    name: &'static str,
    /// Saved stack pointer. Meaningful only while the thread is not running.
    stack_pointer: u64,
    entry: Option<Entry>,
    /// `None` for the boot thread, which uses the stack in the kernel image.
    _stack: Option<Stack>,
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

impl Thread {
    fn new(name: &'static str, entry: Entry) -> Result<Box<Self>, OutOfMemory> {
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
            entry: Some(entry),
            _stack: Some(stack),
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
    if let Some(entry) = entry {
        entry();
    }
    exit()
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
        let restore = t.table[&next].stack_pointer;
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
        name: "boot",
        stack_pointer: 0,
        entry: None,
        _stack: None,
    });
    let idle = Thread::new(
        "idle",
        Box::new(|| {
            loop {
                cpu::wait_for_interrupt();
            }
        }),
    )?;
    let reaper = Thread::new("reaper", Box::new(reap))?;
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

struct Finished {
    done: bool,
    waiter: Option<ThreadId>,
}

/// Waits for a thread to finish. Dropping it lets the thread run on alone.
pub struct JoinHandle {
    finished: Arc<InterruptLock<Finished>>,
}

impl JoinHandle {
    pub fn join(self) {
        loop {
            {
                let mut finished = self.finished.lock();
                if finished.done {
                    return;
                }
                finished.waiter = Some(current());
            }
            // If the thread finishes right here, its wake stays pending and
            // this returns at once.
            block();
        }
    }
}

/// Starts a thread. It runs when the scheduler first chooses it.
pub fn spawn(
    name: &'static str,
    work: impl FnOnce() + Send + 'static,
) -> Result<JoinHandle, OutOfMemory> {
    let finished = Arc::new(InterruptLock::new(Finished {
        done: false,
        waiter: None,
    }));
    let signal = finished.clone();
    let thread = Thread::new(
        name,
        Box::new(move || {
            work();
            let waiter = {
                let mut finished = signal.lock();
                finished.done = true;
                finished.waiter
            };
            if let Some(waiter) = waiter {
                wake(waiter);
            }
        }),
    )?;
    with_threads(|t| {
        let id = t.policy.add();
        t.table.insert(id, thread);
        // So that exiting never has to allocate.
        let missing = t.table.len() - t.exited.len();
        t.exited.reserve(missing);
    });
    Ok(JoinHandle { finished })
}

fn exit() -> ! {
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
    if sync::preemption_allowed() {
        switch();
    } else {
        sync::request_switch();
    }
}

/// Name of the running thread, for fault reports. `None` if there are no
/// threads yet, or if the fault happened inside the scheduler.
pub fn current_name() -> Option<&'static str> {
    let guard = THREADS.try_lock()?;
    let threads = guard.as_ref()?;
    Some(threads.table.get(&threads.policy.current())?.name)
}

/// Number of threads, including the boot, idle and reaper threads.
pub fn count() -> usize {
    with_threads(|t| t.policy.len())
}
