//! System calls. Everything a program passes in is untrusted.

use crate::process::{Process, Source};
use crate::user_space::BadAddress;
use crate::{cpu, interrupts, log};
use alloc::boxed::Box;
use alloc::vec;
use core::fmt::{self, Write};
use ynot_abi::memory::{MAX_MEMORY, region_at};
use ynot_abi::{
    Error, ExitStatus, FOREVER, MAX_LOG, MAX_MESSAGE, MAX_NAME, MAX_POLL, MAX_PROGRAM, ProgramFile,
    call,
};
use ynot_kernel_core::name::Name;

pub enum Outcome {
    /// The status and value registers.
    Return(u64, u64),
    Exit(ExitStatus),
}

impl From<BadAddress> for Error {
    fn from(_: BadAddress) -> Self {
        Self::BadAddress
    }
}

/// Program text with everything but printable ASCII replaced, so that it can
/// neither start a line that looks like the kernel's nor control a terminal.
struct Printable<'a>(&'a [u8]);

impl fmt::Display for Printable<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            let shown = matches!(byte, b' '..=b'~');
            f.write_char(if shown { *byte as char } else { '?' })?;
        }
        Ok(())
    }
}

fn handle(value: u64) -> Result<u32, Error> {
    u32::try_from(value).map_err(|_| Error::BadHandle)
}

/// A length or capacity, which must not exceed `limit`.
fn length(value: u64, limit: usize) -> Result<usize, Error> {
    match usize::try_from(value) {
        Ok(length) if length <= limit => Ok(length),
        _ => Err(Error::TooLong),
    }
}

const MS_PER_TICK: u64 = 1000 / interrupts::TICKS_PER_SECOND as u64;

/// The tick at which a wait of this many milliseconds ends. `None` is never.
fn deadline(milliseconds: u64) -> Option<u64> {
    let now = interrupts::ticks();
    match milliseconds {
        FOREVER => None,
        0 => Some(now),
        // The current tick is already partly over, so it does not count.
        ms => Some(
            now.saturating_add(ms.div_ceil(MS_PER_TICK))
                .saturating_add(1),
        ),
    }
}

/// `None` if it is not a name that a program can have.
fn name(process: &Process, address: u64, size: u64) -> Result<Option<Name>, Error> {
    let mut buffer = [0; MAX_NAME];
    let name = &mut buffer[..length(size, MAX_NAME)?];
    process.space.read(address, name)?;
    Ok(Name::new(name))
}

pub fn handle_call(process: &Process, number: u64, arguments: [u64; 4]) -> Outcome {
    // With AC set, SMAP would not protect the kernel. Entry clears it.
    assert!(cpu::flags() & cpu::FLAG_AC == 0, "AC set in the kernel");
    if number == call::EXIT {
        return Outcome::Exit(ExitStatus::Exited(arguments[0] as u32));
    }
    match perform(process, number, arguments) {
        Ok(value) => Outcome::Return(0, value),
        Err(error) => Outcome::Return(error as u64, 0),
    }
}

fn perform(process: &Process, number: u64, [a, b, c, d]: [u64; 4]) -> Result<u64, Error> {
    match number {
        call::LOG => {
            let mut buffer = [0; MAX_LOG];
            let text = &mut buffer[..length(b, MAX_LOG)?];
            process.space.read(a, text)?;
            log::write(format_args!(
                "[user ] {}: {}\n",
                process.name,
                Printable(text)
            ));
            Ok(0)
        }
        call::CHANNEL => {
            let (first, second) = process.create_channel()?;
            Ok(first as u64 | (second as u64) << 32)
        }
        call::SEND | call::TRY_SEND => {
            let mut message: Box<[u8]> = vec![0; length(c, MAX_MESSAGE)?].into();
            process.space.read(b, &mut message)?;
            process.send(handle(a)?, message, handle(d)?, number == call::SEND)?;
            Ok(0)
        }
        call::RECEIVE => {
            let capacity = length(c, MAX_MESSAGE)?;
            // Before taking a message, which would otherwise be lost.
            process.space.check_writable(b, capacity)?;
            let (message, given) = process.receive(handle(a)?, capacity)?;
            process.space.write(b, &message)?;
            Ok(message.len() as u64 | (given as u64) << 32)
        }
        call::POLL => {
            let mut buffer = [0; 4 * MAX_POLL];
            let list = &mut buffer[..4 * length(b, MAX_POLL)?];
            process.space.read(a, list)?;
            let (handles, _) = list.as_chunks::<4>();
            Ok(process.poll(handles.iter().map(|h| u32::from_le_bytes(*h)), deadline(c)))
        }
        call::CLOSE => process.close(handle(a)?).map(|()| 0),
        call::START => {
            process.check_launcher(handle(a)?)?;
            let name = name(process, b, c)?.ok_or(Error::NotFound)?;
            let started = process.start_program(name, Source::Archive, handle(d)?)?;
            Ok(started as u64)
        }
        call::LOAD => {
            process.check_launcher(handle(a)?)?;
            let mut description = [0; size_of::<ProgramFile>()];
            process.space.read(b, &mut description)?;
            let (fields, _) = description.as_chunks::<8>();
            let field = |index: usize| u64::from_le_bytes(fields[index]);
            let source = Source::Memory {
                space: &process.space,
                address: field(2),
                length: length(field(3), MAX_PROGRAM)?,
            };
            let name = name(process, field(0), field(1))?.ok_or(Error::BadProgram)?;
            Ok(process.start_program(name, source, handle(c)?)? as u64)
        }
        call::WAIT => Ok(process.wait_for(handle(a)?)?.encode()),
        call::STOP => process.stop(handle(a)?).map(|()| 0),
        call::TIME => Ok(interrupts::ticks() * MS_PER_TICK),
        call::MEMORY => Ok(process.create_memory(length(a, MAX_MEMORY)?)? as u64),
        call::VIEW => Ok(process.view_memory(handle(a)?)? as u64),
        call::MAP => Ok(process.map_memory(handle(a)?)?.encode()),
        call::UNMAP => {
            let region = region_at(a).ok_or(Error::BadAddress)?;
            process.space.unmap_shared(region)?;
            Ok(0)
        }
        _ => Err(Error::UnknownCall),
    }
}
