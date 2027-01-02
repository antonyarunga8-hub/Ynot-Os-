//! The first program. It starts the file service, shows what is on the system
//! volume, loads a program from there and checks that they can talk. Then it
//! starts the network and display services, the desktop and the console, and ends when
//! the console does.
#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use ynot_user::abi::devices::init;
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::{Error, ExitStatus};
use ynot_user::display::connect_background;
use ynot_user::files::{entry, load_program, mount, open, read_start};
use ynot_user::{
    Handle, Line, channel, close, poll_for, print, receive, send, send_handle, start, stop, wait,
};

ynot_user::program!(main);

/// How long the desktop has to end, in milliseconds.
const PATIENCE: u64 = 10_000;

const MESSAGES: [&str; 3] = ["hello", "", "from another address space"];

/// Holds a program file while it is loaded. Too large for the stack.
static mut PROGRAM: [u8; 256 << 10] = [0; 256 << 10];

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match run(launcher) {
        Ok(true) => 0,
        Ok(false) => 2,
        Err(error) => {
            print!("failed: {error:?}");
            3
        }
    }
}

/// Returns whether every program behaved. A machine without a system volume, or
/// with a damaged one, is worth reporting but works.
fn run(launcher: Handle) -> Result<bool, Error> {
    let (root, theirs) = channel()?;
    let service = start(launcher, "files", Some(theirs))?;
    let mut good = true;
    match mount(root, Handle(init::DISK)).and_then(|()| show(root)) {
        Ok(()) => {
            good = talk_to_echo(launcher, root)?;
            let (network, first) = start_service(launcher, root, "network", &[init::NETWORK])?;
            let (display, second) = start_service(launcher, root, "display", &[init::DISPLAY])?;
            let keyboard = share_input(display)?;
            let (desktop, third) = start_desktop(launcher, root, display)?;
            run_console(launcher, root, [keyboard, network, display, desktop])?;
            if let Some(desktop) = third {
                // Its channel to the console has closed, so it ends by itself. If
                // not, it must not keep the session open.
                if poll_for(&[desktop], PATIENCE)? == 0 {
                    print!("the desktop does not end, so it is stopped");
                    stop(desktop)?;
                }
                let status = wait(desktop)?;
                if status != ExitStatus::Exited(0) {
                    print!("the desktop ended: {status:?}");
                }
            }
            for service in [first, second].into_iter().flatten() {
                good &= wait(service)? == ExitStatus::Exited(0);
            }
        }
        Err(problem) => print!("no system volume: {problem:?}"),
    }
    close(root)?;
    Ok(wait(service)? == ExitStatus::Exited(0) && good)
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

fn talk_to_echo(launcher: Handle, root: Handle) -> Result<bool, Error> {
    // SAFETY: this program has one thread, and no other reference exists while
    // this one is used.
    let buffer = unsafe { &mut *addr_of_mut!(PROGRAM) };
    let (ours, theirs) = channel()?;
    let echo = match load_program(launcher, root, "programs/echo", "echo", buffer, theirs) {
        Ok(echo) => echo,
        Err(problem) => {
            print!("echo could not be loaded: {problem:?}");
            close(ours)?;
            close(theirs)?;
            return Ok(true);
        }
    };
    let mut buffer = [0; 64];
    for message in MESSAGES {
        send(ours, message.as_bytes())?;
        if receive(ours, &mut buffer)? != message.as_bytes() {
            return Ok(false);
        }
    }
    close(ours)?;
    print!("echo service answered {} messages", MESSAGES.len());
    Ok(wait(echo)? == ExitStatus::Exited(0))
}

/// Starts a service from the system volume and gives it devices. Returns a
/// channel to the service, which is closed if there is none, and its process.
fn start_service(
    launcher: Handle,
    root: Handle,
    name: &str,
    devices: &[u32],
) -> Result<(Handle, Option<Handle>), Error> {
    // SAFETY: as in `talk_to_echo`.
    let buffer = unsafe { &mut *addr_of_mut!(PROGRAM) };
    let (ours, theirs) = channel()?;
    let path = Line::new(format_args!("programs/{name}"));
    let path = core::str::from_utf8(path.as_bytes()).unwrap_or("");
    match load_program(launcher, root, path, name, buffer, theirs) {
        Ok(service) => {
            for device in devices {
                // Fails only if the service has ended, which its clients notice.
                let _ = send_handle(ours, b"", Handle(*device));
            }
            Ok((ours, Some(service)))
        }
        Err(problem) => {
            print!("the {name} service could not be loaded: {problem:?}");
            close(theirs)?;
            Ok((ours, None))
        }
    }
}

/// Gives the display service the mouse and the keyboard, but only if it can use
/// the screen. Otherwise the console needs the keyboard. Returns what to give to
/// the console, which is a closed channel if the service has the keyboard.
fn share_input(display: Handle) -> Result<Handle, Error> {
    let keyboard = Handle(init::KEYBOARD);
    // Fails if the service has ended, or never started.
    if receive(display, &mut [0; 1]) != Ok(&[0]) {
        return Ok(keyboard);
    }
    for device in [Handle(init::MOUSE), keyboard] {
        let _ = send_handle(display, b"", device);
    }
    let (closed, other) = channel()?;
    close(other)?;
    Ok(closed)
}

/// Starts the desktop, if there is a screen for it. The console works without it.
/// Returns what to give to the console, which is a closed channel if there is no
/// desktop, and the process.
fn start_desktop(
    launcher: Handle,
    root: Handle,
    display: Handle,
) -> Result<(Handle, Option<Handle>), Error> {
    // SAFETY: as in `talk_to_echo`.
    let buffer = unsafe { &mut *addr_of_mut!(PROGRAM) };
    let (ours, theirs) = channel()?;
    // Fails if there is no display service, which has been reported.
    let Ok(background) = connect_background(display) else {
        close(theirs)?;
        return Ok((ours, None));
    };
    // The right to this one file, and not to the volume.
    let list = match open(root, "desktop.txt") {
        Ok(list) => list,
        Err(problem) => {
            print!("there is no list of programs: {problem:?}");
            close(background)?;
            close(theirs)?;
            return Ok((ours, None));
        }
    };
    let path = "programs/desktop";
    let desktop = match load_program(launcher, root, path, "desktop", buffer, theirs) {
        Ok(desktop) => desktop,
        Err(problem) => {
            print!("the desktop could not be loaded: {problem:?}");
            [background, list, theirs].into_iter().try_for_each(close)?;
            return Ok((ours, None));
        }
    };
    for handle in [background, list] {
        // Fails only if it has ended, which is reported later.
        if send_handle(ours, b"", handle).is_err() {
            close(handle)?;
        }
    }
    Ok((ours, Some(desktop)))
}

/// Gives the console everything that a person at the keyboard may use, and waits
/// for it to end.
fn run_console(launcher: Handle, root: Handle, services: [Handle; 4]) -> Result<(), Error> {
    // SAFETY: as in `talk_to_echo`.
    let buffer = unsafe { &mut *addr_of_mut!(PROGRAM) };
    // Its own handle, because `run` closes the other one.
    let directory = match open(root, "") {
        Ok(directory) => directory,
        Err(problem) => {
            print!("the console cannot have the volume: {problem:?}");
            return services.into_iter().try_for_each(close);
        }
    };
    let (ours, theirs) = channel()?;
    let path = "programs/console";
    let console = match load_program(launcher, root, path, "console", buffer, theirs) {
        Ok(console) => console,
        Err(problem) => {
            print!("the console could not be loaded: {problem:?}");
            close(directory)?;
            services.into_iter().try_for_each(close)?;
            close(ours)?;
            return close(theirs);
        }
    };
    let [keyboard, network, display, desktop] = services;
    let handles = [
        launcher,
        keyboard,
        Handle(init::SCREEN),
        directory,
        network,
        display,
        desktop,
    ];
    for handle in handles {
        // Fails only if the console has ended, which is reported below.
        if send_handle(ours, b"", handle).is_err() {
            close(handle)?;
        }
    }
    let status = wait(console)?;
    if status != ExitStatus::Exited(0) {
        print!("the console ended: {status:?}");
    }
    close(ours)
}
