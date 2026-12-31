//! What every Ynot OS program needs: an entry point, a panic handler and safe
//! wrappers around the system calls.
#![no_std]

pub mod devices;
pub mod display;
pub mod files;
pub mod memory;
pub mod network;

pub use ynot_abi as abi;

use abi::{Error, ExitStatus, FOREVER, MAX_LOG, NO_HANDLE, ProgramFile, call};
use core::arch::asm;
use core::fmt::{self, Write};

/// Names a kernel object that this program was given or created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct Handle(pub u32);

/// Makes a system call and returns the status and value registers.
///
/// # Safety
/// Any memory that the call writes to must be free for it to change.
pub unsafe fn raw_call(number: u64, arguments: [u64; 4]) -> (u64, u64) {
    let (status, value);
    let [a, b, c, d] = arguments;
    // SAFETY: the kernel preserves every register except these two.
    unsafe {
        asm!("int 0x80", inout("rax") number => status, inout("rdx") c => value,
            in("rdi") a, in("rsi") b, in("r10") d);
    }
    (status, value)
}

fn checked(number: u64, arguments: [u64; 4]) -> Result<u64, Error> {
    // SAFETY: callers in this file pass memory that they borrow suitably.
    let (status, value) = unsafe { raw_call(number, arguments) };
    match status {
        0 => Ok(value),
        code => Err(Error::from_code(code).unwrap_or(Error::UnknownCall)),
    }
}

pub fn exit(code: u32) -> ! {
    let _ = checked(call::EXIT, [code as u64, 0, 0, 0]);
    unreachable!()
}

/// Writes one line to the kernel log.
pub fn log(text: &str) -> Result<(), Error> {
    let arguments = [text.as_ptr() as u64, text.len() as u64, 0, 0];
    checked(call::LOG, arguments).map(drop)
}

/// Creates a channel and returns its two ends.
pub fn channel() -> Result<(Handle, Handle), Error> {
    let both = checked(call::CHANNEL, [0; 4])?;
    Ok((Handle(both as u32), Handle((both >> 32) as u32)))
}

fn send_by(
    number: u64,
    endpoint: Handle,
    message: &[u8],
    give: Option<Handle>,
) -> Result<(), Error> {
    let (address, length) = (message.as_ptr() as u64, message.len() as u64);
    let give = give.map_or(NO_HANDLE, |handle| handle.0) as u64;
    checked(number, [endpoint.0 as u64, address, length, give]).map(drop)
}

/// Waits while the channel is full.
pub fn send(endpoint: Handle, message: &[u8]) -> Result<(), Error> {
    send_by(call::SEND, endpoint, message, None)
}

/// As [`send`]. `give` moves with the message, but stays here if this fails.
pub fn send_handle(endpoint: Handle, message: &[u8], give: Handle) -> Result<(), Error> {
    send_by(call::SEND, endpoint, message, Some(give))
}

/// Fails with [`Error::WouldWait`] instead of waiting.
pub fn try_send(endpoint: Handle, message: &[u8], give: Option<Handle>) -> Result<(), Error> {
    send_by(call::TRY_SEND, endpoint, message, give)
}

/// Waits for a message and returns the part of `buffer` that holds it. Closes a
/// handle that comes with it, so that nobody can fill this program's table.
pub fn receive(endpoint: Handle, buffer: &mut [u8]) -> Result<&[u8], Error> {
    let (message, given) = receive_handle(endpoint, buffer)?;
    if let Some(unwanted) = given {
        close(unwanted)?;
    }
    Ok(message)
}

/// As [`receive`], but returns the handle too.
pub fn receive_handle(
    endpoint: Handle,
    buffer: &mut [u8],
) -> Result<(&[u8], Option<Handle>), Error> {
    let (address, capacity) = (buffer.as_mut_ptr() as u64, buffer.len() as u64);
    let value = checked(call::RECEIVE, [endpoint.0 as u64, address, capacity, 0])?;
    let given = (value >> 32) as u32;
    let given = (given != NO_HANDLE).then_some(Handle(given));
    Ok((&buffer[..value as u32 as usize], given))
}

/// Waits until a channel has something to receive or is closed, or a process has
/// ended. Returns a bit for each handle that is ready. Bad handles always are.
pub fn poll(handles: &[Handle]) -> Result<u64, Error> {
    poll_for(handles, FOREVER)
}

/// As [`poll`], but returns zero if nothing is ready within so many
/// milliseconds.
pub fn poll_for(handles: &[Handle], milliseconds: u64) -> Result<u64, Error> {
    let (address, count) = (handles.as_ptr() as u64, handles.len() as u64);
    checked(call::POLL, [address, count, milliseconds, 0])
}

/// Milliseconds since the system started, in steps of ten.
pub fn time() -> u64 {
    // Cannot fail.
    checked(call::TIME, [0; 4]).unwrap_or(0)
}

pub fn close(handle: Handle) -> Result<(), Error> {
    checked(call::CLOSE, [handle.0 as u64, 0, 0, 0]).map(drop)
}

/// Starts a program. `give` moves to it and becomes its first handle.
pub fn start(launcher: Handle, name: &str, give: Option<Handle>) -> Result<Handle, Error> {
    let give = give.map_or(NO_HANDLE, |handle| handle.0) as u64;
    let (address, length) = (name.as_ptr() as u64, name.len() as u64);
    let process = checked(call::START, [launcher.0 as u64, address, length, give])?;
    Ok(Handle(process as u32))
}

/// As [`start`], but with a program file in this program's memory.
pub fn load(
    launcher: Handle,
    name: &str,
    file: &[u8],
    give: Option<Handle>,
) -> Result<Handle, Error> {
    let give = give.map_or(NO_HANDLE, |handle| handle.0) as u64;
    let description = ProgramFile {
        name_address: name.as_ptr() as u64,
        name_length: name.len() as u64,
        address: file.as_ptr() as u64,
        length: file.len() as u64,
    };
    let address = &raw const description as u64;
    let process = checked(call::LOAD, [launcher.0 as u64, address, give, 0])?;
    Ok(Handle(process as u32))
}

/// Waits for a process to end.
pub fn wait(process: Handle) -> Result<ExitStatus, Error> {
    checked(call::WAIT, [process.0 as u64, 0, 0, 0]).map(ExitStatus::decode)
}

/// Ends a process, whatever it is doing. Returns before it has ended, so use
/// [`wait`] afterwards.
pub fn stop(process: Handle) -> Result<(), Error> {
    checked(call::STOP, [process.0 as u64, 0, 0, 0]).map(drop)
}

/// A line of text. What does not fit is dropped.
pub struct Line {
    text: [u8; MAX_LOG],
    length: usize,
}

impl Line {
    pub fn new(arguments: fmt::Arguments<'_>) -> Self {
        let mut line = Self {
            text: [0; MAX_LOG],
            length: 0,
        };
        // Failing only means that there is less to read.
        let _ = line.write_fmt(arguments);
        line
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.text[..self.length]
    }

    pub fn print(arguments: fmt::Arguments<'_>) {
        let line = Self::new(arguments);
        let text = core::str::from_utf8(line.as_bytes());
        let _ = log(text.unwrap_or("(unprintable)"));
    }
}

impl Write for Line {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let room = MAX_LOG - self.length;
        if text.len() > room {
            return Err(fmt::Error);
        }
        self.text[self.length..self.length + text.len()].copy_from_slice(text.as_bytes());
        self.length += text.len();
        Ok(())
    }
}

#[macro_export]
macro_rules! print {
    ($($argument:tt)*) => { $crate::Line::print(format_args!($($argument)*)) };
}

/// Defines the entry point. The function gets the program's first handle, or
/// `None` if it was started without one, and returns the exit code.
#[macro_export]
macro_rules! program {
    ($main:path) => {
        #[unsafe(no_mangle)]
        extern "C" fn _start(first: u64) -> ! {
            let first = first as u32;
            let given = (first != $crate::abi::NO_HANDLE).then_some($crate::Handle(first));
            $crate::exit($main(given))
        }
    };
}

/// Exit code of a program that panicked.
pub const PANICKED: u32 = 101;

#[panic_handler]
fn panic(info: &core::panic::PanicInfo<'_>) -> ! {
    print!("panicked: {}", info.message());
    exit(PANICKED)
}
