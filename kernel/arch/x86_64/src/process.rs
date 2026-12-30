//! Processes: isolated programs, each with its own memory and handles.

use crate::sync::KernelLock;
use crate::thread::{self, Completion, UserStart};
use crate::user_space::UserSpace;
use crate::{error, info, keyboard, virtio_block};
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use ynot_abi::{
    Error, ExitStatus, MAX_POLL, NO_HANDLE, PROGRAM_END, PROGRAM_START, STACK_SIZE, STACK_TOP,
};
use ynot_elf::Image;
use ynot_kernel_core::archive::Archive;
use ynot_kernel_core::channel::{self, Channel, Received, Sent, Side};
use ynot_kernel_core::handles::HandleTable;
use ynot_kernel_core::scheduler::ThreadId;
use ynot_x86_paging::{Access, MapError, PAGE_SIZE};

/// Together these bound the kernel memory that programs can make it use.
const MAX_PROCESSES: usize = 32;
const MAX_HANDLES: usize = 128;
const _: () = assert!(MAX_POLL <= u64::BITS as usize);

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
/// Processes whose memory has not been released yet.
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PROGRAMS: KernelLock<Option<Archive<'static>>> = KernelLock::new(None);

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
            thread::block();
        }
    }

    /// Whether the other end is open. If so, the caller is woken when it closes.
    pub fn watch(&self) -> bool {
        self.channel.lock().watch(self.side, thread::current())
    }

    /// Waits for a message. A handle that comes with it is closed.
    pub fn receive(&self, limit: usize) -> Result<Box<[u8]>, Error> {
        self.receive_message(limit, true).map(|m| m.data)
    }

    /// `room` is whether the caller can take a handle.
    fn receive_message(&self, limit: usize, room: bool) -> Result<Message, Error> {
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
                Received::Empty => thread::block(),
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

/// What a handle can refer to.
#[derive(Clone)]
pub enum Object {
    Endpoint(Arc<Endpoint>),
    /// Another process, which the holder may wait for.
    Process(Arc<Completion<ExitStatus>>),
    /// The right to start programs.
    Launcher,
}

pub struct Process {
    id: u64,
    pub name: &'static str,
    pub space: UserSpace,
    handles: KernelLock<HandleTable<Object>>,
    ended: Arc<Completion<ExitStatus>>,
}

impl Drop for Process {
    fn drop(&mut self) {
        LIVE.fetch_sub(1, Ordering::Relaxed);
    }
}

fn load_error(error: MapError) -> Error {
    match error {
        MapError::OutOfMemory => Error::OutOfMemory,
        _ => Error::BadProgram,
    }
}

/// Builds the address space for a program file. Returns its entry point too.
fn load(file: &[u8]) -> Result<(UserSpace, u64), Error> {
    let image = Image::parse(file, PROGRAM_START..PROGRAM_END).map_err(|_| Error::BadProgram)?;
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
    name: &str,
    give: impl FnOnce() -> Vec<Object>,
) -> Result<Arc<Completion<ExitStatus>>, Error> {
    let archive = *PROGRAMS.lock();
    let (name, file) = archive.and_then(|a| a.find(name)).ok_or(Error::NotFound)?;
    if LIVE.fetch_add(1, Ordering::Relaxed) >= MAX_PROCESSES {
        LIVE.fetch_sub(1, Ordering::Relaxed);
        return Err(Error::LimitReached);
    }
    let (space, entry) = load(file).inspect_err(|_| {
        LIVE.fetch_sub(1, Ordering::Relaxed);
    })?;
    let ended = Arc::new(Completion::new());
    // From here on, dropping the process undoes the count.
    let process = Process {
        id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
        name,
        space,
        handles: KernelLock::new(HandleTable::new(MAX_HANDLES)),
        ended: ended.clone(),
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
    prepared.launch(process, start);
    Ok(ended)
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
        let message = endpoint.receive_message(limit, room)?;
        let given = match message.handle {
            Some(object) => self.handles.lock().insert(object),
            None => Ok(NO_HANDLE),
        };
        Ok((message.data, given.map_err(|_| Error::LimitReached)?))
    }

    /// Waits until receiving from one of the handles would not wait. Returns a
    /// bit for each that is ready, or zero if there are no handles.
    pub fn poll(&self, handles: impl Iterator<Item = u32>) -> u64 {
        let ends: Vec<_> = handles.map(|handle| self.endpoint(handle)).collect();
        if ends.is_empty() {
            return 0;
        }
        loop {
            let caller = thread::current();
            let mut ready = 0;
            for (index, end) in ends.iter().enumerate() {
                let is_ready = match end {
                    Ok(end) => end.channel.lock().poll(end.side, caller),
                    // Receiving fails at once.
                    Err(_) => true,
                };
                ready |= (is_ready as u64) << index;
            }
            if ready != 0 {
                return ready;
            }
            thread::block();
        }
    }

    pub fn close(&self, handle: u32) -> Result<(), Error> {
        // Taken out first, so that the object is dropped without the lock.
        let object = self.handles.lock().remove(handle);
        object.map(drop).ok_or(Error::BadHandle)
    }

    pub fn start_program(&self, launcher: u32, name: &str, give: u32) -> Result<u32, Error> {
        if !matches!(self.object(launcher)?, Object::Launcher) {
            return Err(Error::BadHandle);
        }
        if give != NO_HANDLE {
            self.object(give)?;
        } else if self.handles.lock().room() == 0 {
            return Err(Error::LimitReached);
        }
        // Only this process's one thread uses the table, so there is still room
        // afterwards, and `give` is still there.
        let ended = start(name, || {
            self.handles.lock().remove(give).into_iter().collect()
        })?;
        let inserted = self.handles.lock().insert(Object::Process(ended));
        inserted.map_err(|_| Error::LimitReached)
    }

    pub fn wait_for(&self, handle: u32) -> Result<ExitStatus, Error> {
        match self.object(handle)? {
            Object::Process(ended) => Ok(ended.wait()),
            _ => Err(Error::BadHandle),
        }
    }

    /// Closes everything the process held and reports how it ended. Its thread
    /// must exit straight afterwards; its memory is released after that.
    pub fn finish(&self, status: ExitStatus) {
        if let ExitStatus::Faulted(_) = status {
            error!("process", "'{}' ({}) was stopped", self.name, self.id);
        }
        let handles: Vec<_> = self.handles.lock().take_all();
        drop(handles);
        self.ended.finish(status);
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
    ]);
    Ok(start("init", || handles)?.wait())
}
