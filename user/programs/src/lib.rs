//! Shared by the test programs.
#![no_std]

use ynot_user::abi::devices::init;
use ynot_user::abi::files::{Kind, MAX_FILE_NAME};
use ynot_user::files::{entry, info, open, read};
use ynot_user::{Handle, channel, close, receive, send_handle, start};

/// Starts the display service and gives it its devices. Returns a channel to it,
/// and its process.
pub fn start_display(
    launcher: Handle,
    mouse: Handle,
    keyboard: Handle,
) -> Result<(Handle, Handle), &'static str> {
    let (service, theirs) = channel().map_err(|_| "no channel")?;
    let process = start(launcher, "display", Some(theirs)).map_err(|_| "no service")?;
    send_handle(service, b"", Handle(init::DISPLAY)).map_err(|_| "no service")?;
    if receive(service, &mut [0; 1]) != Ok(&[0]) {
        return Err("the service is not ready");
    }
    for device in [mouse, keyboard] {
        send_handle(service, b"", device).map_err(|_| "no service")?;
    }
    Ok((service, process))
}

/// In place of a device that a test keeps for itself.
pub fn no_device() -> Result<Handle, &'static str> {
    let (closed, other) = channel().map_err(|_| "no channel")?;
    close(other).map_err(|_| "not closed")?;
    Ok(closed)
}

/// Checks a directory in which every file is named after its length and holds
/// the pattern in `tools/ynot.py`.
pub fn check_files(directory: Handle) -> Result<(), &'static str> {
    let count = info(directory).map_err(|_| "no directory")?.length;
    if count < 5 {
        return Err("too few files");
    }
    for index in 0..count {
        let mut name = [0; MAX_FILE_NAME];
        let (info, name) = entry(directory, index, &mut name).map_err(|_| "no entry")?;
        if info.kind != Kind::File || name.parse() != Ok(info.length) {
            return Err("a file had the wrong length");
        }
        let file = open(directory, name).map_err(|_| "a file did not open")?;
        let mut offset = 0;
        // Not a multiple of anything, so that reads start everywhere.
        let mut buffer = [0; 1500];
        loop {
            let read = read(file, offset, &mut buffer).map_err(|_| "a read failed")?;
            let expected = |i: usize| ((offset + i as u64) * 31 + info.length) as u8;
            if (0..read).any(|i| buffer[i] != expected(i)) {
                return Err("a file had the wrong contents");
            }
            offset += read as u64;
            if read < buffer.len() {
                break;
            }
        }
        if offset != info.length {
            return Err("a file ended early");
        }
        close(file).map_err(|_| "a file did not close")?;
    }
    Ok(())
}

/// A long calculation whose state lives in registers. The result is wrong if
/// an interrupt or a switch between programs changes any of them.
pub fn churn(seed: u64) -> u32 {
    let mut v = [seed, !seed, seed ^ 0x5555, seed << 7, seed >> 3, seed + 99];
    for round in 0..100_000u64 {
        for i in 0..v.len() {
            let other = v[(i + 1) % v.len()];
            v[i] = v[i]
                .rotate_left(13)
                .wrapping_mul(5)
                .wrapping_add(other ^ round);
        }
    }
    v.iter().fold(0, |a, b| a ^ b) as u32
}
