//! Replaces `init` in a test image. Shares memory with a program that keeps the
//! rules, then with ones that do not.
#![no_std]
#![no_main]

use ynot_user::abi::ExitStatus::{self, Exited, Faulted, Stopped};
use ynot_user::abi::memory::{MAX_MEMORY, MAX_REGIONS, PAGE, region_address};
use ynot_user::abi::{Error, call};
use ynot_user::memory::{SharedMemory, create, open, read_only};
use ynot_user::{
    Handle, channel, close, print, raw_call, receive, send, send_handle, start, stop, wait,
};

ynot_user::program!(main);

const PAGE_FAULT: ExitStatus = Faulted(14);
const PAGE_WORDS: usize = PAGE / 4;

type Outcome = Result<(), &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    // The inner result says what was wrong.
    match run(launcher) {
        Ok(Ok(())) => {
            print!("sharing test passed");
            0
        }
        Ok(Err(problem)) => {
            print!("SHARING FAILED: {problem}");
            2
        }
        Err(error) => {
            print!("SHARING FAILED: a call failed: {error:?}");
            3
        }
    }
}

fn run(launcher: Handle) -> Result<Outcome, Error> {
    for step in [
        check_mapping as fn(Handle) -> Result<Outcome, Error>,
        check_two_programs,
        check_violations,
        check_lifetime,
        check_limits,
        check_exhaustion,
    ] {
        let outcome = step(launcher)?;
        if outcome.is_err() {
            return Ok(outcome);
        }
    }
    Ok(Ok(()))
}

macro_rules! check {
    ($good:expr, $problem:literal) => {
        if !$good {
            return Ok(Err($problem));
        }
    };
}

/// Makes a call that writes to no memory but its own.
fn plain_call(number: u64, first: u64) -> Result<u64, Error> {
    // SAFETY: only used for calls that change no memory that anyone refers to.
    let (status, value) = unsafe { raw_call(number, [first, 0, 0, 0]) };
    Error::from_code(status).map_or(Ok(value), Err)
}

fn check_mapping(_: Handle) -> Result<Outcome, Error> {
    let (handle, memory) = create(PAGE_WORDS * 2 + 1)?;
    check!(memory.len() == PAGE_WORDS * 3, "the size was wrong");
    check!(
        (0..memory.len()).all(|index| memory.get(index) == 0),
        "new memory was not empty"
    );
    let last = memory.len() - 1;
    memory.set(0, 1);
    memory.set(last, 2);

    // The same memory a second time, and once more only for reading.
    let again = open(handle)?;
    let view = read_only(handle)?;
    let seen = open(view)?;
    check!(again.address() != memory.address(), "one address twice");
    check!(memory.is_writable() && again.is_writable(), "not writable");
    check!(!seen.is_writable(), "a view was writable");
    again.set(1, 3);
    for memory in [&memory, &again, &seen] {
        let words = (memory.get(0), memory.get(1), memory.get(last));
        check!(words == (1, 3, 2), "the contents differ");
    }
    // A view of a view is no more than a view.
    let copy = read_only(view)?;
    check!(!open(copy)?.is_writable(), "a view became writable");
    close(copy)?;

    // The kernel keeps to the same rules on a program's behalf.
    let (ours, theirs) = channel()?;
    send(ours, b"abcd")?;
    let receive_at = |memory: &SharedMemory| {
        let arguments = [theirs.0 as u64, memory.address(), 4, 0];
        // SAFETY: shared memory may change at any time.
        let (status, _) = unsafe { raw_call(call::RECEIVE, arguments) };
        Error::from_code(status)
    };
    let refused = receive_at(&seen) == Some(Error::BadAddress);
    check!(refused, "the kernel wrote to a view");
    check!(receive_at(&memory).is_none(), "the kernel did not write");
    let text = u32::from_le_bytes(*b"abcd");
    check!(seen.get(0) == text, "the kernel wrote something else");
    close(ours)?;
    close(theirs)?;

    // Memory stays without its handles.
    close(handle)?;
    close(view)?;
    memory.set(5, 5);
    drop(memory);
    check!(seen.get(5) == 5, "memory was lost with a handle");
    Ok(Ok(()))
}

/// Starts the attacker and gives it a handle to shared memory.
fn begin(launcher: Handle, behaviour: &str, give: Handle) -> Result<(Handle, Handle), Error> {
    let (ours, theirs) = channel()?;
    let process = start(launcher, "attack", Some(theirs))?;
    let mut message = [0; 32];
    message[1..=behaviour.len()].copy_from_slice(behaviour.as_bytes());
    send(ours, &message[..=behaviour.len()])?;
    send_handle(ours, b"", give)?;
    Ok((ours, process))
}

fn end((channel, process): (Handle, Handle)) -> Result<ExitStatus, Error> {
    let status = wait(process)?;
    close(channel)?;
    close(process)?;
    Ok(status)
}

fn check_two_programs(launcher: Handle) -> Result<Outcome, Error> {
    let (handle, memory) = create(MAX_MEMORY / 4)?;
    memory.set(0, 0x1234);
    // Giving it away leaves the mapping.
    let partner = begin(launcher, "share", handle)?;
    check!(receive(partner.0, &mut [0; 8])? == b"ready", "no partner");
    let last = memory.len() - 1;
    check!(
        memory.get(last) == 0x1235,
        "the partner's change is missing"
    );
    memory.set(last / 2, 0x4321);
    send(partner.0, b"go")?;
    check!(end(partner)? == Exited(0), "the partner saw something else");
    Ok(Ok(()))
}

fn check_violations(launcher: Handle) -> Result<Outcome, Error> {
    let (handle, memory) = create(PAGE_WORDS)?;
    // Returns at once if anyone executes it.
    memory.fill(0, PAGE_WORDS, 0xC3C3_C3C3);
    for behaviour in [
        "write-shared",
        "execute-shared",
        "past-shared",
        "after-unmap",
    ] {
        let program = begin(launcher, behaviour, read_only(handle)?)?;
        if end(program)? != PAGE_FAULT {
            print!("in '{behaviour}'");
            return Ok(Err("a program was not stopped"));
        }
    }
    // Writing is allowed here, and executing still is not.
    let program = begin(launcher, "execute-shared", copy_of(&memory)?)?;
    check!(end(program)? == PAGE_FAULT, "writable memory was executed");
    // Has a handle, but did not map it.
    let program = begin(launcher, "unmapped-shared", handle)?;
    check!(end(program)? == PAGE_FAULT, "memory appeared by itself");
    let unchanged = (0..memory.len()).all(|index| memory.get(index) == 0xC3C3_C3C3);
    check!(unchanged, "a view was written to");
    Ok(Ok(()))
}

/// Writable memory with the same contents, that nothing here refers to.
fn copy_of(memory: &SharedMemory) -> Result<Handle, Error> {
    let (handle, copy) = create(memory.len())?;
    copy.fill(0, memory.len(), memory.get(0));
    Ok(handle)
}

fn check_lifetime(launcher: Handle) -> Result<Outcome, Error> {
    // The creator lets go while the partner still uses it.
    let (handle, memory) = create(PAGE_WORDS)?;
    memory.set(0, 0x1234);
    let partner = begin(launcher, "share", handle)?;
    check!(receive(partner.0, &mut [0; 8])? == b"ready", "no partner");
    memory.set((memory.len() - 1) / 2, 0x4321);
    drop(memory);
    // Would take the memory if it had been released.
    let (other, filled) = create(PAGE_WORDS * 64)?;
    filled.fill(0, filled.len(), u32::MAX);
    send(partner.0, b"go")?;
    check!(
        end(partner)? == Exited(0),
        "memory went while it was in use"
    );

    // The other way around: the partner is stopped in the middle.
    let (handle, memory) = create(PAGE_WORDS)?;
    let partner = begin(launcher, "hold-shared", handle)?;
    check!(receive(partner.0, &mut [0; 8])? == b"ready", "no partner");
    stop(partner.1)?;
    check!(end(partner)? == Stopped, "the partner did not stop");
    memory.set(0, 7);
    check!(memory.get(0) == 7, "memory went with a stopped program");

    // What was released comes back empty.
    drop(filled);
    close(other)?;
    let (handle, memory) = create(PAGE_WORDS * 256)?;
    let is_empty = (0..memory.len()).all(|index| memory.get(index) == 0);
    check!(is_empty, "old contents came back");
    close(handle)?;

    // In a message that nobody reads.
    let (ours, theirs) = channel()?;
    send_handle(ours, b"", create(PAGE_WORDS)?.0)?;
    close(theirs)?;
    close(ours)?;
    Ok(Ok(()))
}

fn check_limits(_: Handle) -> Result<Outcome, Error> {
    let too_long = create(MAX_MEMORY / 4 + 1).err() == Some(Error::TooLong);
    check!(too_long, "memory over the limit");
    let (handle, first) = create(0)?;
    check!(first.len() == PAGE_WORDS, "the smallest size was wrong");
    let mut mapped = [const { None }; MAX_REGIONS - 1];
    for slot in &mut mapped {
        *slot = Some(open(handle)?);
    }
    let refused = open(handle).err() == Some(Error::LimitReached);
    check!(refused, "too many mappings");
    let reused = mapped[7].take().map(|memory| memory.address());
    let next = open(handle)?;
    check!(
        Some(next.address()) == reused,
        "a region was not free again"
    );
    next.set(0, 9);
    check!(first.get(0) == 9, "the wrong memory in a used region");
    drop((next, mapped, first));
    // Neither twice, nor anything but the start of shared memory.
    for address in [
        region_address(0),
        region_address(MAX_REGIONS),
        0x40_0000,
        0,
        u64::MAX,
    ] {
        let refused = plain_call(call::UNMAP, address) == Err(Error::BadAddress);
        check!(refused, "something else was unmapped");
    }
    let memory = open(handle)?;
    let inside = plain_call(call::UNMAP, memory.address() + PAGE as u64);
    check!(inside == Err(Error::BadAddress), "unmapped from the middle");
    check!(memory.get(0) == 9, "it was unmapped all the same");
    let as_channel = send(handle, b"x") == Err(Error::BadHandle);
    check!(as_channel, "memory was used as a channel");
    close(handle)?;
    Ok(Ok(()))
}

/// Takes all it can get. Others must still be able to work.
fn check_exhaustion(launcher: Handle) -> Result<Outcome, Error> {
    let (spare, memory) = create(PAGE_WORDS)?;
    let mut taken = [None; 100];
    let mut count = 0;
    let mut total = 0;
    // First in large pieces, then in small ones.
    for words in [MAX_MEMORY / 4, PAGE_WORDS * 256] {
        loop {
            check!(count < taken.len(), "there was no end of memory");
            // Without mapping it, which has its own limits.
            match plain_call(call::MEMORY, words as u64 * 4) {
                Ok(handle) => taken[count] = Some(Handle(handle as u32)),
                Err(Error::OutOfMemory) => break,
                Err(error) => return Err(error),
            }
            count += 1;
            total += words * 4;
        }
    }
    // Half of what these tests run with, at most.
    check!(total <= 128 << 20, "one program took nearly everything");
    check!(count > 2, "there was hardly any memory");
    memory.set(0, 0x1234);
    let partner = begin(launcher, "share", spare)?;
    check!(receive(partner.0, &mut [0; 8])? == b"ready", "no partner");
    memory.set((memory.len() - 1) / 2, 0x4321);
    send(partner.0, b"go")?;
    check!(end(partner)? == Exited(0), "others could not work");
    for handle in taken.into_iter().flatten() {
        close(handle)?;
    }
    // All of it is there again.
    close(create(MAX_MEMORY / 4)?.0)?;
    Ok(Ok(()))
}
