//! Replaces `init` in the test image. Runs every attack and checks that each
//! ends as it should while everything else keeps working.
#![no_std]
#![no_main]

use ynot_programs::churn;
use ynot_user::abi::ExitStatus::{self, Exited, Faulted};
use ynot_user::abi::{Error, MAX_MESSAGE};
use ynot_user::{
    Handle, channel, close, poll, print, receive, receive_handle, send, send_handle, start,
    try_send, wait,
};

ynot_user::program!(main);

const DIVIDE: ExitStatus = Faulted(0);
const DEBUG: ExitStatus = Faulted(1);
const INVALID_OPCODE: ExitStatus = Faulted(6);
const NO_DEVICE: ExitStatus = Faulted(7);
const PROTECTION: ExitStatus = Faulted(13);
const PAGE_FAULT: ExitStatus = Faulted(14);

const ATTACKS: [(&str, ExitStatus); 28] = [
    ("read-null", PAGE_FAULT),
    ("read-kernel", PAGE_FAULT),
    ("read-direct-map", PAGE_FAULT),
    ("write-kernel", PAGE_FAULT),
    ("execute-kernel", PAGE_FAULT),
    ("write-code", PAGE_FAULT),
    ("write-constant", PAGE_FAULT),
    ("execute-stack", PAGE_FAULT),
    ("execute-data", PAGE_FAULT),
    ("above-stack", PAGE_FAULT),
    ("stack-overflow", PAGE_FAULT),
    ("divide", DIVIDE),
    ("invalid-opcode", INVALID_OPCODE),
    ("halt", PROTECTION),
    ("mask-interrupts", PROTECTION),
    ("port-io", PROTECTION),
    ("read-cr3", PROTECTION),
    ("write-msr", PROTECTION),
    ("load-tables", PROTECTION),
    ("fake-timer", PROTECTION),
    ("breakpoint", PROTECTION),
    ("single-step", DEBUG),
    ("vector-registers", INVALID_OPCODE),
    ("x87", NO_DEVICE),
    ("system-calls", Exited(0)),
    ("alignment-flag", Exited(0)),
    ("wild-stack", Exited(0)),
    ("handles", Exited(0)),
];

type Outcome = Result<(), &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match run(launcher) {
        Ok(()) => {
            print!("isolation test passed ({} attacks)", ATTACKS.len());
            0
        }
        Err(problem) => {
            print!("ISOLATION FAILED: {problem}");
            2
        }
    }
}

/// Starts one attack. Returns our end of its channel and its process.
fn begin(launcher: Handle, name: &str, seed: u8) -> Result<(Handle, Handle), Error> {
    let (ours, theirs) = channel()?;
    let process = start(launcher, "attack", Some(theirs))?;
    let mut message = [0; 32];
    message[0] = seed;
    message[1..=name.len()].copy_from_slice(name.as_bytes());
    send(ours, &message[..=name.len()])?;
    Ok((ours, process))
}

fn finish((channel, process): (Handle, Handle)) -> Result<ExitStatus, Error> {
    let status = wait(process)?;
    close(channel)?;
    close(process)?;
    Ok(status)
}

fn run(launcher: Handle) -> Outcome {
    // Runs until the machine stops. Without preemption nothing below would.
    begin(launcher, "spin", 0).map_err(|_| "spin did not start")?;

    for (name, expected) in ATTACKS {
        let status = begin(launcher, name, 0).and_then(finish);
        if status != Ok(expected) {
            print!("'{name}' ended with {status:?}, expected {expected:?}");
            return Err("an attack was not contained");
        }
    }
    let forged = begin(launcher, "forge-log", 0).and_then(finish);
    if forged != Ok(Exited(0)) {
        return Err("forge-log");
    }
    registers(launcher)?;
    memory(launcher)?;
    channels(launcher)?;
    transfers(launcher).map_err(|_| "a call failed while sending handles")??;
    programs(launcher)
}

/// Several programs calculate at once, and none disturbs another's registers.
fn registers(launcher: Handle) -> Outcome {
    let seeds = [3, 4, 5];
    let started = seeds.map(|seed| begin(launcher, "registers", seed));
    for (seed, process) in seeds.into_iter().zip(started) {
        if process.and_then(finish) != Ok(Exited(churn(seed as u64))) {
            return Err("registers were not preserved");
        }
    }
    Ok(())
}

/// Two programs use the same addresses, and neither sees the other's data.
fn memory(launcher: Handle) -> Outcome {
    let seeds = [0x11, 0x22];
    let started = seeds.map(|seed| begin(launcher, "memory", seed));
    for process in started {
        let (channel, _) = process.map_err(|_| "memory did not start")?;
        receive(channel, &mut [0; 8]).map_err(|_| "memory did not get ready")?;
    }
    for process in started {
        let (channel, _) = process.map_err(|_| "memory did not start")?;
        send(channel, b"go").map_err(|_| "memory did not continue")?;
    }
    for process in started {
        if process.and_then(finish) != Ok(Exited(0)) {
            return Err("memory was not private");
        }
    }
    Ok(())
}

/// Closes the channel to an echo service, which must then end by itself.
fn end_echo((channel, process): (Handle, Handle)) -> Outcome {
    let status = close(channel).and_then(|()| wait(process));
    let closed = close(process);
    if status == Ok(Exited(0)) && closed.is_ok() {
        Ok(())
    } else {
        Err("echo did not end when its channel closed")
    }
}

fn begin_echo(launcher: Handle) -> Result<(Handle, Handle), Error> {
    let (ours, theirs) = channel()?;
    match start(launcher, "echo", Some(theirs)) {
        Ok(process) => Ok((ours, process)),
        Err(error) => {
            // A failed start must leave the handle here.
            close(theirs)?;
            close(ours)?;
            Err(error)
        }
    }
}

/// Messages of many sizes, several in flight at once.
fn channels(launcher: Handle) -> Outcome {
    const IN_FLIGHT: usize = 3;
    let echo = begin_echo(launcher).map_err(|_| "echo did not start")?;
    let length = |round: usize, part: usize| (round * 37 + part * 400) % (MAX_MESSAGE + 1);
    let mut buffer = [0; MAX_MESSAGE];
    for round in 0..100 {
        for part in 0..IN_FLIGHT {
            let message = &mut buffer[..length(round, part)];
            message.fill((round + part) as u8);
            send(echo.0, message).map_err(|_| "a message was not sent")?;
        }
        for part in 0..IN_FLIGHT {
            let message = receive(echo.0, &mut buffer).map_err(|_| "no answer from echo")?;
            let expected = (round + part) as u8;
            if message.len() != length(round, part) || message.iter().any(|b| *b != expected) {
                return Err("a message was changed");
            }
        }
    }
    end_echo(echo)
}

/// Starting programs without limit must fail cleanly, and those already running
/// must not notice.
fn programs(launcher: Handle) -> Outcome {
    let mut running = [None; 100];
    let mut count = 0;
    let error = loop {
        match begin_echo(launcher) {
            Ok(echo) => running[count] = Some(echo),
            Err(error) => break error,
        }
        count += 1;
    };
    if error != Error::LimitReached || count < 10 {
        return Err("the process limit did not apply");
    }
    running.into_iter().flatten().try_for_each(end_echo)
}

/// Handles in messages. The inner result says what was wrong.
fn transfers(launcher: Handle) -> Result<Outcome, Error> {
    let mut buffer = [0; 16];
    let (a, b) = channel()?;
    let (c, d) = channel()?;
    let (e, f) = channel()?;

    // One moves, still works, and is gone from here under its old name.
    send(c, b"early")?;
    send_handle(a, b"take", d)?;
    if send(d, b"x") != Err(Error::BadHandle) {
        return Ok(Err("a sent handle still works"));
    }
    let (message, given) = receive_handle(b, &mut buffer)?;
    let (true, Some(d)) = (message == b"take", given) else {
        return Ok(Err("a handle did not arrive"));
    };
    if receive(d, &mut buffer)? != b"early" {
        return Ok(Err("a sent channel lost a message"));
    }

    // Refused, and the handle stays.
    if send_handle(a, b"", b) != Err(Error::BadHandle)
        || send_handle(a, b"", a) != Err(Error::BadHandle)
        || send_handle(a, b"", Handle(99)) != Err(Error::BadHandle)
    {
        return Ok(Err("a channel was sent through itself"));
    }
    // An end with an unread handle cannot go into another: that is how a circle
    // would begin.
    send_handle(a, b"", c)?;
    if send_handle(e, b"", b) != Err(Error::Busy) {
        return Ok(Err("an end with a handle inside was sent"));
    }
    // A second handle would wait, and so would one for an end on its way.
    if try_send(a, b"", Some(d)) != Err(Error::WouldWait) {
        return Ok(Err("two handles wait in one channel"));
    }
    let (_, Some(c)) = receive_handle(b, &mut buffer)? else {
        return Ok(Err("a handle did not arrive"));
    };
    send_handle(e, b"", b)?;
    if try_send(a, b"", Some(d)) != Err(Error::WouldWait) {
        return Ok(Err("a handle was sent to an end on its way"));
    }
    let (_, Some(b)) = receive_handle(f, &mut buffer)? else {
        return Ok(Err("a handle did not arrive"));
    };
    send(c, b"kept")?;
    if receive(d, &mut buffer)? != b"kept" {
        return Ok(Err("a refused handle was damaged"));
    }

    // Closing a channel closes what is on its way in it.
    send_handle(a, b"", d)?;
    close(b)?;
    if receive(c, &mut buffer) != Err(Error::Closed) {
        return Ok(Err("a handle outlived its message"));
    }
    if send_handle(a, b"", c) != Err(Error::Closed) || close(c).is_err() {
        return Ok(Err("a failed send took the handle"));
    }
    close(a)?;

    // Without room for a handle, the message stays until there is.
    let (g, h) = channel()?;
    send_handle(e, b"full", g)?;
    let mut filling = [None; 200];
    let mut count = 0;
    loop {
        match channel() {
            Ok((x, y)) => {
                // Leaves one more each time.
                close(x)?;
                filling[count] = Some(y);
                count += 1;
            }
            Err(Error::LimitReached) => break,
            Err(error) => return Err(error),
        }
    }
    // A channel needs two, so there is still room for one.
    filling[count] = Some(start(launcher, "echo", None)?);
    if receive_handle(f, &mut buffer) != Err(Error::LimitReached) {
        return Ok(Err("a handle arrived without room for it"));
    }
    close(h)?;
    let (message, given) = receive_handle(f, &mut buffer)?;
    if (message, given) != (b"full", Some(h)) {
        return Ok(Err("a message was lost for lack of room"));
    }
    close(h)?;
    for handle in filling.into_iter().flatten() {
        close(handle)?;
    }

    // Polling reports every channel that is ready, and bad handles.
    let (g, h) = channel()?;
    send(g, b"x")?;
    if poll(&[f, h, Handle(999), g])? != 0b0110 || poll(&[])? != 0 {
        return Ok(Err("polling was wrong"));
    }
    close(g)?;
    close(h)?;
    close(e)?;
    if poll(&[f])? != 1 {
        return Ok(Err("polling missed a closed channel"));
    }
    close(f)?;
    Ok(Ok(()))
}
