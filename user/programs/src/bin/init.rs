//! The first program. It checks that programs can talk, starts the file service,
//! shows what is on the system volume, and ends.
#![no_std]
#![no_main]

use ynot_user::abi::devices::init;
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::{Error, ExitStatus};
use ynot_user::files::{entry, mount, read_start};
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
            // A machine without a system volume is worth reporting, but works.
            match use_volume(launcher) {
                Ok(true) => {}
                Ok(false) => return 4,
                Err(problem) => print!("no system volume: {problem:?}"),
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

/// Returns whether the file service ended as it should.
fn use_volume(launcher: Handle) -> Result<bool, FileError> {
    let lost = |_: Error| FileError::NoAnswer;
    let (root, theirs) = channel().map_err(lost)?;
    let service = start(launcher, "files", Some(theirs)).map_err(lost)?;
    let shown = mount(root, Handle(init::DISK)).and_then(|()| show(root));
    close(root).map_err(lost)?;
    let ended = wait(service).map_err(lost)?;
    shown?;
    Ok(ended == ExitStatus::Exited(0))
}

fn show(root: Handle) -> Result<(), FileError> {
    let mut name = [0; MAX_FILE_NAME];
    for index in 0.. {
        match entry(root, index, &mut name) {
            Ok((info, name)) if info.kind == Kind::File => {
                print!("volume: {name}, {} bytes", info.length)
            }
            Ok((info, name)) => print!("volume: {name}/, {} entries", info.length),
            Err(FileError::NotFound) => break,
            Err(error) => return Err(error),
        }
    }
    let mut text = [0; 128];
    let length = read_start(root, "welcome.txt", &mut text)?;
    print!("{}", text[..length].trim_ascii_end().escape_ascii());
    Ok(())
}
