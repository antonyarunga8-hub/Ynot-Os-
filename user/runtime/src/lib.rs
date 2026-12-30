//! What every Ynot OS program needs: an entry point, a panic handler and safe
//! wrappers around the system calls.
#![no_std]

pub mod devices;

pub use ynot_abi as abi;

use abi::{Error, ExitStatus, MAX_LOG, NO_HANDLE, call};
use core::arch::asm;
use core::fmt::{self, Write};

/// Names a kernel object that this program was given or created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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

pub fn send(endpoint: Handle, message: &[u8]) -> Result<(), Error> {
    let (address, length) = (message.as_ptr() as u64, message.len() as u64);
    checked(call::SEND, [endpoint.0 as u64, address, length, 0]).map(drop)
}

/// Waits for a message and returns the part of `buffer` that holds it.
pub fn receive(endpoint: Handle, buffer: &mut [u8]) -> Result<&[u8], Error> {
    let (address, capacity) = (buffer.as_mut_ptr() as u64, buffer.len() as u64);
    let length = checked(call::RECEIVE, [endpoint.0 as u64, address, capacity, 0])?;
    Ok(&buffer[..length as usize])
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

/// Waits for a process to end.
pub fn wait(process: Handle) -> Result<ExitStatus, Error> {
    checked(call::WAIT, [process.0 as u64, 0, 0, 0]).map(ExitStatus::decode)
}

/// A log line under construction. Text that does not fit is dropped.
pub struct Line {
    text: [u8; MAX_LOG],
    length: usize,
}

impl Line {
    pub fn print(arguments: fmt::Arguments<'_>) {
        let mut line = Self {
            text: [0; MAX_LOG],
            length: 0,
        };
        // Both failures only mean that there is less to read in the log.
        let _ = line.write_fmt(arguments);
        let text = core::str::from_utf8(&line.text[..line.length]);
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
