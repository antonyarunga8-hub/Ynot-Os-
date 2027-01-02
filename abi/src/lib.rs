//! The contract between Ynot OS programs and the kernel.
//!
//! A program puts a call number in RAX and up to four arguments in RDI, RSI,
//! RDX and R10, then executes `int 0x80`. The kernel returns a status in RAX,
//! zero for success or an [`Error`], and a value in RDX. It preserves every
//! other register. Unstable: programs and kernel are built together for now.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod devices;
pub mod display;
pub mod files;
pub mod memory;
pub mod network;

pub const VECTOR: u8 = 0x80;

/// Call numbers, with their arguments and the value they return.
pub mod call {
    /// (code). Never returns.
    pub const EXIT: u64 = 0;
    /// (address, length). Writes one line to the kernel log.
    pub const LOG: u64 = 1;
    /// () -> both ends of a new channel: one handle in each 32-bit half.
    pub const CHANNEL: u64 = 2;
    /// (endpoint, address, length, handle to give or [`NO_HANDLE`]). Waits while
    /// the channel is full. The given handle moves with the message, but stays
    /// if the call fails.
    ///
    /// [`NO_HANDLE`]: super::NO_HANDLE
    pub const SEND: u64 = 3;
    /// (endpoint, address, capacity) -> length in the low 32 bits, and the
    /// handle that came with the message or [`NO_HANDLE`] in the high ones.
    /// Waits for a message.
    ///
    /// [`NO_HANDLE`]: super::NO_HANDLE
    pub const RECEIVE: u64 = 4;
    /// (handle).
    pub const CLOSE: u64 = 5;
    /// (launcher, name address, name length, handle to give or [`NO_HANDLE`])
    /// -> process. The given handle moves to the new program.
    ///
    /// [`NO_HANDLE`]: super::NO_HANDLE
    pub const START: u64 = 6;
    /// (process) -> an encoded [`ExitStatus`]. Waits for the process to end.
    ///
    /// [`ExitStatus`]: super::ExitStatus
    pub const WAIT: u64 = 7;
    /// (address of 32-bit handles, count, milliseconds) -> a bit for each that is
    /// ready. Waits until one is, or until the time is over, which gives zero.
    /// [`FOREVER`] is no limit. A channel is ready if receiving from it would not wait, and
    /// a process once it has ended. A bad handle counts as ready too, so adding
    /// one makes this return at once.
    ///
    /// [`FOREVER`]: super::FOREVER
    pub const POLL: u64 = 8;
    /// As [`SEND`], but fails instead of waiting.
    pub const TRY_SEND: u64 = 9;
    /// (launcher, address of a [`ProgramFile`], handle to give or [`NO_HANDLE`])
    /// -> process. As [`START`], but with a program from the caller's memory.
    ///
    /// [`NO_HANDLE`]: super::NO_HANDLE
    /// [`ProgramFile`]: super::ProgramFile
    pub const LOAD: u64 = 10;
    /// (process). Ends it, whatever it is doing. Returns at once; use [`WAIT`]
    /// to know when it has ended. Does nothing if it already has.
    pub const STOP: u64 = 11;
    /// () -> milliseconds since the system started.
    pub const TIME: u64 = 12;
    /// (bytes) -> new shared memory, filled with zeros. The size is rounded up to
    /// whole pages, and to at least one.
    pub const MEMORY: u64 = 13;
    /// (memory) -> another handle to the same memory, which allows only reading.
    pub const VIEW: u64 = 14;
    /// (memory) -> an encoded [`Mapping`]. Makes the memory appear in this
    /// program, writable if the handle allows it. It stays until [`UNMAP`], even
    /// if every handle is closed.
    ///
    /// [`Mapping`]: super::memory::Mapping
    pub const MAP: u64 = 15;
    /// (address of a region). The memory disappears from this program.
    pub const UNMAP: u64 = 16;
}

/// Describes a program to load, which must follow the same rules as the ones in
/// the boot archive.
#[derive(Clone, Copy, Debug)]
#[repr(C)]
pub struct ProgramFile {
    /// 1 to 16 lower-case letters, digits and hyphens.
    pub name_address: u64,
    pub name_length: u64,
    pub address: u64,
    /// At most [`MAX_PROGRAM`].
    pub length: u64,
}

/// Stands for "none" where a handle is optional.
pub const NO_HANDLE: u32 = u32::MAX;

/// No limit on how long to wait.
pub const FOREVER: u64 = u64::MAX;

pub const MAX_LOG: usize = 200;
pub const MAX_MESSAGE: usize = 1024;
pub const MAX_NAME: usize = 16;
pub const MAX_POLL: usize = 64;

/// Whether a program can be called this.
pub fn is_program_name(name: &[u8]) -> bool {
    let is_good = |byte: &u8| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'-');
    (1..=MAX_NAME).contains(&name.len()) && name.iter().all(is_good)
}

/// The largest program file that can be loaded.
pub const MAX_PROGRAM: usize = 1 << 20;

/// Where a program's segments may be placed. Everything outside is refused.
pub const PROGRAM_START: u64 = 0x40_0000;
pub const PROGRAM_END: u64 = PROGRAM_START + (16 << 20);
/// The stack ends here. The memory below it is never mapped.
pub const STACK_TOP: u64 = 0x7FFF_FFF0_0000;
pub const STACK_SIZE: u64 = 64 << 10;

macro_rules! errors {
    ($($(#[$doc:meta])* $name:ident = $code:literal,)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        #[repr(u64)]
        pub enum Error { $($(#[$doc])* $name = $code,)* }

        impl Error {
            /// `None` for zero, which means success, and for unknown codes.
            pub fn from_code(code: u64) -> Option<Self> {
                match code { $($code => Some(Self::$name),)* _ => None }
            }
        }
    };
}

errors! {
    UnknownCall = 1,
    /// Part of the range is not the program's own memory, or is read-only.
    BadAddress = 2,
    /// No such handle, or it refers to the wrong kind of object.
    BadHandle = 3,
    /// Over a limit in this crate, or a message larger than the buffer.
    TooLong = 4,
    /// The other end of the channel is gone.
    Closed = 5,
    /// Too many handles, processes or mappings.
    LimitReached = 6,
    OutOfMemory = 7,
    NotFound = 8,
    /// The program file or its name was rejected.
    BadProgram = 9,
    /// The channel end holds an unread handle, so it cannot be sent.
    Busy = 10,
    /// The call would have to wait.
    WouldWait = 11,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStatus {
    Exited(u32),
    /// Stopped by the kernel after this processor exception.
    Faulted(u8),
    /// Ended by a program that holds a handle to it.
    Stopped,
}

const FAULTED: u64 = 1 << 32;
const STOPPED: u64 = 2 << 32;

impl ExitStatus {
    pub fn encode(self) -> u64 {
        match self {
            Self::Exited(code) => code as u64,
            Self::Faulted(vector) => FAULTED | vector as u64,
            Self::Stopped => STOPPED,
        }
    }

    pub fn decode(value: u64) -> Self {
        if value & STOPPED != 0 {
            Self::Stopped
        } else if value & FAULTED != 0 {
            Self::Faulted(value as u8)
        } else {
            Self::Exited(value as u32)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exit_status_survives_encoding() {
        for status in [
            ExitStatus::Exited(0),
            ExitStatus::Exited(u32::MAX),
            ExitStatus::Faulted(0),
            ExitStatus::Faulted(14),
            ExitStatus::Stopped,
        ] {
            assert_eq!(ExitStatus::decode(status.encode()), status);
        }
    }

    #[test]
    fn error_codes_round_trip_and_zero_is_success() {
        assert_eq!(Error::from_code(0), None);
        for code in 1..=11 {
            assert_eq!(Error::from_code(code).unwrap() as u64, code);
        }
        assert_eq!(Error::from_code(12), None);
    }
}
