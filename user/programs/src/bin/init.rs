//! The first program. It starts the echo service, checks that they can talk,
//! and ends. It will start the system's real services once there are any.
#![no_std]
#![no_main]

use ynot_user::abi::devices::init;
use ynot_user::abi::{Error, ExitStatus};
use ynot_user::devices::disk_capacity;
use ynot_user::{Handle, channel, close, print, receive, send, start, wait};

ynot_user::program!(main);

const MESSAGES: [&str; 3] = ["hello", "", "from another address space"];

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match talk_to_echo(launcher) {
        Ok(true) => {
            print!("echo service answered {} messages", MESSAGES.len());
            match disk_capacity(Handle(init::DISK)) {
                Ok(sectors) => print!("disk has {sectors} sectors"),
                Err(problem) => print!("disk: {problem:?}"),
            }
            0
        }
        Ok(false) => 2,
        Err(error) => {
            print!("failed: {error:?}");
            3
        }
    }
}

fn talk_to_echo(launcher: Handle) -> Result<bool, Error> {
    let (ours, theirs) = channel()?;
    let echo = start(launcher, "echo", Some(theirs))?;
    let mut buffer = [0; 64];
    for message in MESSAGES {
        send(ours, message.as_bytes())?;
        if receive(ours, &mut buffer)? != message.as_bytes() {
            return Ok(false);
        }
    }
    close(ours)?;
    Ok(wait(echo)? == ExitStatus::Exited(0))
}
