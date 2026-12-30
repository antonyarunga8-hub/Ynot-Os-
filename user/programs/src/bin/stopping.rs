//! Replaces `init` in a test image. Stops programs in every state that they can
//! be in, and checks that nothing of them is left.
#![no_std]
#![no_main]

use ynot_user::abi::ExitStatus::{self, Exited, Stopped};
use ynot_user::abi::{Error, MAX_MESSAGE};
use ynot_user::{
    Handle, channel, close, poll, print, receive, send, send_handle, start, stop, wait,
};

ynot_user::program!(main);

type Outcome = Result<(), &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    // The inner result says what was wrong.
    match run(launcher) {
        Ok(Ok(())) => {
            print!("stopping test passed");
            0
        }
        Ok(Err(problem)) => {
            print!("STOPPING FAILED: {problem}");
            2
        }
        Err(error) => {
            print!("STOPPING FAILED: a call failed: {error:?}");
            3
        }
    }
}

/// Returns our end of its channel and its process.
fn begin(launcher: Handle, behaviour: &str) -> Result<(Handle, Handle), Error> {
    let (ours, theirs) = channel()?;
    let process = start(launcher, "attack", Some(theirs))?;
    let mut message = [0; 32];
    message[1..=behaviour.len()].copy_from_slice(behaviour.as_bytes());
    send(ours, &message[..=behaviour.len()])?;
    Ok((ours, process))
}

/// Gives another program time to get where it is going.
fn let_others_run(launcher: Handle) -> Result<(), Error> {
    for _ in 0..3 {
        let (ours, theirs) = channel()?;
        let echo = start(launcher, "echo", Some(theirs))?;
        send(ours, b"x")?;
        receive(ours, &mut [0; 8])?;
        close(ours)?;
        wait(echo)?;
        close(echo)?;
    }
    Ok(())
}

/// Reads what was sent before the other end closed.
fn drain(channel: Handle) -> Result<usize, Error> {
    let mut count = 0;
    loop {
        match receive(channel, &mut [0; MAX_MESSAGE]) {
            Ok(_) => count += 1,
            Err(Error::Closed) => return Ok(count),
            Err(error) => return Err(error),
        }
    }
}

/// Stops it, and checks that it ended for that reason and let go of its end.
fn end((channel, process): (Handle, Handle)) -> Result<ExitStatus, Error> {
    stop(process)?;
    let status = wait(process)?;
    // Again, after it has ended.
    stop(process)?;
    drain(channel)?;
    close(channel)?;
    close(process)?;
    Ok(status)
}

fn run(launcher: Handle) -> Result<Outcome, Error> {
    // Calculating, calling the kernel, and waiting: for room in a channel, for
    // any of several, and for a message.
    for behaviour in ["spin", "call-forever", "send-forever", "poll-forever"] {
        let program = begin(launcher, behaviour)?;
        let_others_run(launcher)?;
        if end(program)? != Stopped {
            print!("in '{behaviour}'");
            return Ok(Err("a program did not stop"));
        }
    }
    let (ours, theirs) = channel()?;
    let echo = start(launcher, "echo", Some(theirs))?;
    let_others_run(launcher)?;
    if end((ours, echo))? != Stopped {
        return Ok(Err("a waiting program did not stop"));
    }

    // Usually before it has run at all.
    for _ in 0..20 {
        let (ours, theirs) = channel()?;
        send(ours, b"x")?;
        let echo = start(launcher, "echo", Some(theirs))?;
        stop(echo)?;
        if wait(echo)? != Stopped || drain(ours)? > 1 {
            return Ok(Err("a new program did not stop"));
        }
        close(ours)?;
        close(echo)?;
    }

    // Waiting for another program, which must not notice.
    let (ours, theirs) = channel()?;
    let other = start(launcher, "echo", Some(theirs))?;
    let waiting = begin(launcher, "wait-forever")?;
    send_handle(waiting.0, b"", other)?;
    let_others_run(launcher)?;
    if end(waiting)? != Stopped {
        return Ok(Err("a program that waits for another did not stop"));
    }
    send(ours, b"alive")?;
    if receive(ours, &mut [0; 8])? != b"alive" {
        return Ok(Err("stopping one program disturbed another"));
    }
    close(ours)?;

    // Itself. It must not get as far as sending.
    let (ours, process) = begin(launcher, "stop-self")?;
    send_handle(ours, b"", process)?;
    if drain(ours)? != 0 {
        return Ok(Err("a program went on after stopping itself"));
    }
    close(ours)?;

    // One that has ended keeps the status it ended with.
    let (ours, theirs) = channel()?;
    let echo = start(launcher, "echo", Some(theirs))?;
    close(ours)?;
    if poll(&[Handle(999)])? != 1 || wait(echo)? != Exited(0) {
        return Ok(Err("echo did not end"));
    }
    stop(echo)?;
    if wait(echo)? != Exited(0) {
        return Ok(Err("stopping changed how a program had ended"));
    }
    close(echo)?;

    // Far more than can exist at once, so each must make room for the next. Two
    // busy ones share the processor at any time.
    let mut previous = begin(launcher, "spin")?;
    for _ in 0..60 {
        let next = begin(launcher, "spin")?;
        if end(previous)? != Stopped {
            return Ok(Err("one of many programs did not stop"));
        }
        previous = next;
    }
    if end(previous)? != Stopped {
        return Ok(Err("the last program did not stop"));
    }
    Ok(Ok(()))
}
