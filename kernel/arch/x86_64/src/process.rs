//! Processes: isolated programs, each with its own memory and handles.

use crate::claim::Claim;
use crate::shared_memory::SharedMemory;
use crate::sync::KernelLock;
use crate::thread::{self, Completion, UserStart};
use crate::user_space::UserSpace;
use crate::{display, error, info, interrupts, keyboard, mouse, screen, virtio_block, virtio_net};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use ynot_abi::memory::Mapping;
use ynot_abi::{
    Error, ExitStatus, MAX_POLL, NO_HANDLE, PROGRAM_END, PROGRAM_START, STACK_SIZE, STACK_TOP,
};
use ynot_elf::{Image, Segment};
use ynot_kernel_core::archive::Archive;
use ynot_kernel_core::channel::{self, Channel, Received, Sent, Side};
use ynot_kernel_core::handles::HandleTable;
use ynot_kernel_core::name::Name;
use ynot_kernel_core::scheduler::ThreadId;
use ynot_x86_paging::{Access, MapError, PAGE_SIZE};

/// Together these bound the kernel memory that programs can make it use.
const MAX_PROCESSES: usize = 32;
const MAX_HANDLES: usize = 128;
const _: () = assert!(MAX_POLL <= u64::BITS as usize);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static PROGRAMS: KernelLock<Option<Archive<'static>>> = KernelLock::new(None);

/// One of the places for processes, until dropped.
struct Slot;

impl Slot {
    fn take() -> Result<Self, Error> {
        // Counted before checking, and uncounted by dropping.
        let slot = Self;
        if LIVE.fetch_add(1, Ordering::Relaxed) >= MAX_PROCESSES {
            return Err(Error::LimitReached);
        }
        Ok(slot)
    }
}

/// Processes whose memory has not been released yet.
static LIVE: AtomicUsize = AtomicUsize::new(0);

impl Drop for Slot {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Where a program file is.
pub enum Source<'a> {
    Archive,
    /// In a running program's memory. Not trusted, and may change until copied.
    Memory {
        space: &'a UserSpace,
        address: u64,
        length: usize,
    },
}

/// Waits on behalf of whoever is running. A program that has been stopped never
/// sees the error, because it ends when the call does.
fn wait_for_wake() -> Result<(), Error> {
    thread::block_unless_stopped(None).map_err(|_| Error::Closed)
}

fn wake_waiter(waiter: Option<ThreadId>) {
    if let Some(waiter) = waiter {
        thread::wake(waiter);
    }
}

type Message = channel::Message<Object>;

/// One end of a channel. Dropping it closes that end.
pub struct Endpoint {
    channel: Arc<KernelLock<Channel<ThreadId, Object>>>,
    side: Side,
}

impl Endpoint {
    pub fn pair() -> (Self, Self) {
        let channel = Arc::new(KernelLock::new(Channel::new()));
        let end = |side| Self {
            channel: channel.clone(),
            side,
        };
        (end(Side::A), end(Side::B))
    }

    /// Sends a message without a handle. Waits while the channel is full.
    pub fn send(&self, data: Box<[u8]>) -> Result<(), Error> {
        self.send_message(Message { data, handle: None }, true)
    }

    /// As [`Self::send`], but fails instead of waiting.
    pub fn try_send(&self, data: Box<[u8]>) -> Result<(), Error> {
        self.send_message(Message { data, handle: None }, false)
    }

    /// An end that the message carries must have departed.
    fn send_message(&self, mut message: Message, wait: bool) -> Result<(), Error> {
        loop {
            let caller = thread::current();
            let sent = self.channel.lock().send(self.side, message, caller);
            match sent {
                Sent::Done { wake } => {
                    wake_waiter(wake);
                    return Ok(());
                }
                Sent::Closed => return Err(Error::Closed),
                Sent::Full(_) if !wait => return Err(Error::WouldWait),
                Sent::Full(unsent) => message = unsent,
            }
            wait_for_wake()?;
        }
    }

    /// Whether the other end is open. If so, the caller is woken when it closes.
    pub fn watch(&self) -> bool {
        self.channel.lock().watch(self.side, thread::current())
    }

    /// Waits for a message. A handle that comes with it is closed.
    pub fn receive(&self, limit: usize) -> Result<Box<[u8]>, Error> {
        self.receive_message(limit, true, true).map(|m| m.data)
    }

    /// As [`Self::receive`], but returns what came with it too.
    pub fn receive_object(&self, limit: usize) -> Result<(Box<[u8]>, Option<Object>), Error> {
        self.receive_message(limit, true, true)
            .map(|m| (m.data, m.handle))
    }

    /// As [`Self::receive`], but fails instead of waiting. The caller is then
    /// woken when there may be something.
    pub fn try_receive(&self, limit: usize) -> Result<Box<[u8]>, Error> {
        self.receive_message(limit, true, false).map(|m| m.data)
    }

    /// `room` is whether the caller can take a handle.
    fn receive_message(&self, limit: usize, room: bool, wait: bool) -> Result<Message, Error> {
        loop {
            let caller = thread::current();
            let received = self.channel.lock().receive(self.side, limit, room, caller);
            match received {
                Received::Message { message, wake } => {
                    wake_waiter(wake);
                    if let Some(Object::Endpoint(end)) = &message.handle {
                        end.arrive();
                    }
                    return Ok(message);
                }
                Received::Closed => return Err(Error::Closed),
                Received::TooLong => return Err(Error::TooLong),
                Received::NoRoom => return Err(Error::LimitReached),
                Received::Empty if !wait => return Err(Error::WouldWait),
                Received::Empty => wait_for_wake()?,
            }
        }
    }

    fn arrive(&self) {
        let wake = self.channel.lock().arrive(self.side);
        wake_waiter(wake);
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        let (wake, unread) = self.channel.lock().close(self.side);
        wake_waiter(wake);
        // Closes the ends in these messages. They hold none themselves, so this
        // goes no deeper.
        drop(unread);
    }
}

/// The part of a process that outlives it.
struct Fate {
    ended: Completion<ExitStatus>,
    stopping: AtomicBool,
}

/// A process as seen by whoever holds a handle to it.
#[derive(Clone)]
pub struct Child {
    fate: Arc<Fate>,
    /// Identifiers are not reused, so this is harmless once the thread is gone.
    thread: ThreadId,
}

impl Child {
    fn stop(&self) {
        // In this order, so that the thread sees the first after the second.
        self.fate.stopping.store(true, Ordering::Release);
        thread::wake(self.thread);
    }
}

/// What a handle can refer to.
#[derive(Clone)]
pub enum Object {
    Endpoint(Arc<Endpoint>),
    /// Another process, which the holder may wait for and stop.
    Process(Child),
    /// The right to start programs.
    Launcher,
    Memory {
        memory: Arc<SharedMemory>,
        writable: bool,
    },
}

pub struct Process {
    id: u64,
    pub name: Name,
    pub space: UserSpace,
    handles: KernelLock<HandleTable<Object>>,
    fate: Arc<Fate>,
    /// Last, so that the memory is released first.
    _slot: Slot,
}

fn load_error(error: MapError) -> Error {
    match error {
        MapError::OutOfMemory => Error::OutOfMemory,
        _ => Error::BadProgram,
    }
}

/// Builds the address space for a program file. Returns its entry point too.
fn load(file: &[u8], claim: &Claim) -> Result<(UserSpace, u64), Error> {
    let image = Image::parse(file, PROGRAM_START..PROGRAM_END).map_err(|_| Error::BadProgram)?;
    let pages = |segment: &Segment| segment.mem_size.div_ceil(PAGE_SIZE) as usize;
    let wanted =
        image.segments().iter().map(pages).sum::<usize>() + (STACK_SIZE / PAGE_SIZE) as usize;
    claim.check(wanted)?;
    let mut space = UserSpace::new().map_err(load_error)?;
    for segment in image.segments() {
        let access = Access {
            writable: segment.writable,
            executable: segment.executable,
            uncached: false,
        };
        // The parser checked that these bytes are inside the file.
        let data = &file[segment.file_offset..segment.file_offset + segment.file_size];
        let mut chunks = data.chunks(PAGE_SIZE as usize);
        for offset in (0..segment.mem_size).step_by(PAGE_SIZE as usize) {
            let contents = chunks.next().unwrap_or(&[]);
            space
                .add_page(segment.vaddr + offset, contents, access)
                .map_err(load_error)?;
        }
    }
    for page in (STACK_TOP - STACK_SIZE..STACK_TOP).step_by(PAGE_SIZE as usize) {
        space
            .add_page(page, &[], Access::READ_WRITE)
            .map_err(load_error)?;
    }
    Ok((space, image.entry))
}

/// Starts a program. `give` runs only once nothing can fail any more, and
/// returns the objects that become the program's first handles, in order.
fn start(
    name: Name,
    source: Source<'_>,
    give: impl FnOnce() -> Vec<Object>,
) -> Result<Child, Error> {
    let slot = Slot::take()?;
    // Also bounds the memory for copies of program files to one at a time.
    let claim = Claim::begin();
    let (space, entry) = match source {
        Source::Archive => {
            let archive = *PROGRAMS.lock();
            load(
                archive.and_then(|a| a.find(name)).ok_or(Error::NotFound)?,
                &claim,
            )?
        }
        Source::Memory {
            space,
            address,
            length,
        } => {
            let mut copy = Vec::new();
            copy.try_reserve_exact(length)
                .map_err(|_| Error::OutOfMemory)?;
            copy.resize(length, 0);
            space.read(address, &mut copy)?;
            load(&copy, &claim)?
        }
    };
    drop(claim);
    let fate = Arc::new(Fate {
        ended: Completion::new(),
        stopping: AtomicBool::new(false),
    });
    let process = Process {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        name,
        space,
        handles: KernelLock::new(HandleTable::new(MAX_HANDLES)),
        fate: fate.clone(),
        _slot: slot,
    };
    let prepared = thread::prepare(name).map_err(|_| Error::OutOfMemory)?;
    let mut argument = NO_HANDLE;
    for object in give() {
        // A new table has room for far more than anyone gives.
        if let Ok(handle) = process.handles.lock().insert(object) {
            argument = argument.min(handle);
        }
    }
    let start = UserStart {
        entry,
        // As after a call instruction, which is what compiled code expects.
        stack: STACK_TOP - 8,
        argument: argument as u64,
    };
    let thread = prepared.launch(process, start);
    Ok(Child { fate, thread })
}

impl Process {
    fn object(&self, handle: u32) -> Result<Object, Error> {
        self.handles
            .lock()
            .get(handle)
            .cloned()
            .ok_or(Error::BadHandle)
    }

    fn endpoint(&self, handle: u32) -> Result<Arc<Endpoint>, Error> {
        match self.object(handle)? {
            Object::Endpoint(endpoint) => Ok(endpoint),
            _ => Err(Error::BadHandle),
        }
    }

    pub fn create_channel(&self) -> Result<(u32, u32), Error> {
        let mut handles = self.handles.lock();
        if handles.room() < 2 {
            return Err(Error::LimitReached);
        }
        let (a, b) = Endpoint::pair();
        let mut add = |end| {
            handles
                .insert(Object::Endpoint(Arc::new(end)))
                .map_err(|_| Error::LimitReached)
        };
        Ok((add(a)?, add(b)?))
    }

    /// `give` moves with the message, but stays here if sending fails.
    pub fn send(&self, to: u32, data: Box<[u8]>, give: u32, wait: bool) -> Result<(), Error> {
        let endpoint = self.endpoint(to)?;
        if give == NO_HANDLE {
            return endpoint.send_message(Message { data, handle: None }, wait);
        }
        let object = self.object(give)?;
        let travelling = match &object {
            // In its own inbox, nobody could ever receive it.
            Object::Endpoint(end) if Arc::ptr_eq(&end.channel, &endpoint.channel) => {
                return Err(Error::BadHandle);
            }
            Object::Endpoint(end) => Some(end.clone()),
            _ => None,
        };
        if let Some(end) = &travelling
            && !end.channel.lock().depart(end.side)
        {
            return Err(Error::Busy);
        }
        let message = Message {
            data,
            handle: Some(object),
        };
        if let Err(error) = endpoint.send_message(message, wait) {
            if let Some(end) = travelling {
                end.arrive();
            }
            return Err(error);
        }
        // Only this process's one thread uses the table, so it is still there.
        self.close(give)
    }

    /// Returns the message and the handle that came with it, or `NO_HANDLE`.
    pub fn receive(&self, from: u32, limit: usize) -> Result<(Box<[u8]>, u32), Error> {
        let endpoint = self.endpoint(from)?;
        let room = self.handles.lock().room() > 0;
        let message = endpoint.receive_message(limit, room, true)?;
        let given = match message.handle {
            Some(object) => self.handles.lock().insert(object),
            None => Ok(NO_HANDLE),
        };
        Ok((message.data, given.map_err(|_| Error::LimitReached)?))
    }

    /// Waits until a channel has something to receive, or a process has ended.
    /// Returns a bit for each that is ready, or zero once `deadline` is over. With
    /// neither handles nor a deadline, it does not wait.
    pub fn poll(&self, handles: impl Iterator<Item = u32>, deadline: Option<u64>) -> u64 {
        let objects: Vec<_> = handles.map(|handle| self.object(handle)).collect();
        if objects.is_empty() && deadline.is_none() {
            return 0;
        }
        loop {
            let caller = thread::current();
            let mut ready = 0;
            for (index, object) in objects.iter().enumerate() {
                let is_ready = match object {
                    Ok(Object::Endpoint(end)) => end.channel.lock().poll(end.side, caller),
                    Ok(Object::Process(child)) => child.fate.ended.poll(caller),
                    // Using these fails at once.
                    Ok(Object::Launcher | Object::Memory { .. }) | Err(_) => true,
                };
                ready |= (is_ready as u64) << index;
            }
            if ready != 0 {
                return ready;
            }
            let is_over = deadline.is_some_and(|deadline| interrupts::ticks() >= deadline);
            if is_over || thread::block_unless_stopped(deadline).is_err() {
                return 0;
            }
        }
    }

    fn insert(&self, object: Object) -> Result<u32, Error> {
        // What does not fit is dropped once the lock is released.
        let inserted = self.handles.lock().insert(object);
        inserted.map_err(|_| Error::LimitReached)
    }

    pub fn create_memory(&self, bytes: usize) -> Result<u32, Error> {
        if self.handles.lock().room() == 0 {
            return Err(Error::LimitReached);
        }
        let memory = Arc::new(SharedMemory::new(bytes)?);
        self.insert(Object::Memory {
            memory,
            writable: true,
        })
    }

    fn memory(&self, handle: u32) -> Result<(Arc<SharedMemory>, bool), Error> {
        match self.object(handle)? {
            Object::Memory { memory, writable } => Ok((memory, writable)),
            _ => Err(Error::BadHandle),
        }
    }

    /// Another handle to the same memory, which allows only reading.
    pub fn view_memory(&self, handle: u32) -> Result<u32, Error> {
        let (memory, _) = self.memory(handle)?;
        self.insert(Object::Memory {
            memory,
            writable: false,
        })
    }

    pub fn map_memory(&self, handle: u32) -> Result<Mapping, Error> {
        let (memory, writable) = self.memory(handle)?;
        let pages = memory.frames().len();
        let region = self.space.map_shared(memory, writable)?;
        Ok(Mapping {
            region,
            pages,
            writable,
        })
    }

    pub fn close(&self, handle: u32) -> Result<(), Error> {
        // Taken out first, so that the object is dropped without the lock.
        let object = self.handles.lock().remove(handle);
        object.map(drop).ok_or(Error::BadHandle)
    }

    /// The right to start programs.
    pub fn check_launcher(&self, handle: u32) -> Result<(), Error> {
        match self.object(handle)? {
            Object::Launcher => Ok(()),
            _ => Err(Error::BadHandle),
        }
    }

    /// The caller must have checked the launcher.
    pub fn start_program(&self, name: Name, source: Source<'_>, give: u32) -> Result<u32, Error> {
        if give != NO_HANDLE {
            self.object(give)?;
        } else if self.handles.lock().room() == 0 {
            return Err(Error::LimitReached);
        }
        // Only this process's one thread uses the table, so there is still room
        // afterwards, and `give` is still there.
        let child = start(name, source, || {
            self.handles.lock().remove(give).into_iter().collect()
        })?;
        let inserted = self.handles.lock().insert(Object::Process(child));
        inserted.map_err(|_| Error::LimitReached)
    }

    fn child(&self, handle: u32) -> Result<Child, Error> {
        match self.object(handle)? {
            Object::Process(child) => Ok(child),
            _ => Err(Error::BadHandle),
        }
    }

    pub fn wait_for(&self, handle: u32) -> Result<ExitStatus, Error> {
        let child = self.child(handle)?;
        // As for `wait_for_wake`.
        child.fate.ended.wait_for_program().ok_or(Error::Closed)
    }

    pub fn stop(&self, handle: u32) -> Result<(), Error> {
        self.child(handle).map(|child| child.stop())
    }

    /// Whether it must end as soon as it holds nothing in the kernel.
    pub fn is_stopping(&self) -> bool {
        self.fate.stopping.load(Ordering::Acquire)
    }

    /// Closes everything the process held and reports how it ended. Its thread
    /// must exit straight afterwards; its memory is released after that.
    pub fn finish(&self, status: ExitStatus) {
        match status {
            ExitStatus::Exited(_) => {}
            ExitStatus::Faulted(_) => {
                error!("process", "'{}' ({}) was stopped", self.name, self.id);
            }
            ExitStatus::Stopped => {
                info!("process", "'{}' ({}) was asked to stop", self.name, self.id);
            }
        }
        let handles: Vec<_> = self.handles.lock().take_all();
        drop(handles);
        self.fate.ended.finish(status);
    }
}

pub fn install(archive: Archive<'static>) {
    for (name, file) in archive.entries() {
        info!("process", "program '{name}', {} bytes", file.len());
    }
    *PROGRAMS.lock() = Some(archive);
}

/// Starts a kernel thread that runs a driver, and returns a program's end of
/// the channel to it. The program cannot tell where the driver runs.
fn connect(name: &'static str, serve: fn(Endpoint)) -> Result<Object, Error> {
    let (client, driver) = Endpoint::pair();
    thread::spawn(name, move || serve(driver)).map_err(|_| Error::OutOfMemory)?;
    Ok(Object::Endpoint(Arc::new(client)))
}

/// Runs the first program and waits for it to end. It alone gets the right to
/// start others, and access to devices.
pub fn run_init() -> Result<ExitStatus, Error> {
    // In the order that `ynot_abi::devices::init` promises.
    let handles = Vec::from([
        Object::Launcher,
        connect("keyboard", keyboard::serve)?,
        connect("disk", virtio_block::serve)?,
        connect("screen", screen::serve)?,
        connect("network", virtio_net::serve)?,
        connect("display", display::serve)?,
        connect("mouse", mouse::serve)?,
    ]);
    let name = Name::new(b"init").ok_or(Error::NotFound)?;
    Ok(start(name, Source::Archive, || handles)?.fate.ended.wait())
}
