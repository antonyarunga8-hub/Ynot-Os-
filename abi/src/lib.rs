//! The contract between Ynot OS programs and the kernel.
//!
//! A program puts a call number in RAX and up to four arguments in RDI, RSI,
//! RDX and R10, then executes `int 0x80`. The kernel returns a status in RAX,
//! zero for success or an [`Error`], and a value in RDX. It preserves every
//! other register. Unstable: programs and kernel are built together for now.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub mod devices;

pub const VECTOR: u8 = 0x80;

/// Call numbers, with their arguments and the value they return.
pub mod call {
    /// (code). Never returns.
    pub const EXIT: u64 = 0;
    /// (address, length). Writes one line to the kernel log.
    pub const LOG: u64 = 1;
    /// () -> both ends of a new channel: one handle in each 32-bit half.
    pub const CHANNEL: u64 = 2;
    /// (endpoint, address, length). Waits while the channel is full.
    pub const SEND: u64 = 3;
    /// (endpoint, address, capacity) -> length. Waits for a message.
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
}

/// Stands for "none" where a handle is optional.
pub const NO_HANDLE: u32 = u32::MAX;

pub const MAX_LOG: usize = 200;
pub const MAX_MESSAGE: usize = 1024;
pub const MAX_NAME: usize = 16;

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
    /// Too many handles or processes.
    LimitReached = 6,
    OutOfMemory = 7,
    NotFound = 8,
    /// The program file was rejected.
    BadProgram = 9,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExitStatus {
    Exited(u32),
    /// Stopped by the kernel after this processor exception.
    Faulted(u8),
}

const FAULTED: u64 = 1 << 32;

impl ExitStatus {
    pub fn encode(self) -> u64 {
        match self {
            Self::Exited(code) => code as u64,
            Self::Faulted(vector) => FAULTED | vector as u64,
        }
    }

    pub fn decode(value: u64) -> Self {
        if value & FAULTED == 0 {
            Self::Exited(value as u32)
        } else {
            Self::Faulted(value as u8)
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
        ] {
            assert_eq!(ExitStatus::decode(status.encode()), status);
        }
    }

    #[test]
    fn error_codes_round_trip_and_zero_is_success() {
        assert_eq!(Error::from_code(0), None);
        for code in 1..=9 {
            assert_eq!(Error::from_code(code).unwrap() as u64, code);
        }
        assert_eq!(Error::from_code(10), None);
    }
}
