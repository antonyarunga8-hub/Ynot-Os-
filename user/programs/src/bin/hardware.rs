//! Replaces `init` in a test image. Checks every sector of a disk with known
//! contents, then a line typed on the keyboard.
#![no_std]
#![no_main]

use ynot_user::abi::devices::{MAX_SECTORS, SECTOR_SIZE, init};
use ynot_user::devices::{DeviceError, disk_capacity, read_disk, read_key};
use ynot_user::{Handle, print, receive, send};

ynot_user::program!(main);

const DISK: Handle = Handle(init::DISK);
const KEYBOARD: Handle = Handle(init::KEYBOARD);

fn main(_: Option<Handle>) -> u32 {
    match check_disk().and_then(|()| check_keyboard()) {
        Ok(()) => 0,
        Err(problem) => {
            print!("HARDWARE FAILED: {problem}");
            1
        }
    }
}

/// `tools/ynot.py` writes the same pattern: every word depends on its position.
fn is_correct(sector: u64, data: &[u8]) -> bool {
    let (words, rest) = data.as_chunks::<8>();
    let first = sector * (SECTOR_SIZE / 8) as u64;
    let expected = |index: usize| (first + index as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    rest.is_empty()
        && words
            .iter()
            .enumerate()
            .all(|(i, word)| u64::from_le_bytes(*word) == expected(i))
}

fn check_disk() -> Result<(), &'static str> {
    let capacity = disk_capacity(DISK).map_err(|_| "no disk")?;
    let mut buffer = [0; MAX_SECTORS as usize * SECTOR_SIZE];
    for sector in (0..capacity).step_by(MAX_SECTORS as usize) {
        read_disk(DISK, sector, &mut buffer).map_err(|_| "a read failed")?;
        if !is_correct(sector, &buffer) {
            return Err("a sector had the wrong contents");
        }
    }
    let one = &mut buffer[..SECTOR_SIZE];
    // Requests that must be refused, without harm to the next good one.
    for sector in [capacity, capacity + 1, u64::MAX] {
        if read_disk(DISK, sector, one) != Err(DeviceError::Failed) {
            return Err("a read past the end was not refused");
        }
    }
    if read_disk(DISK, capacity - 1, &mut [0; 2 * SECTOR_SIZE]) != Err(DeviceError::Failed) {
        return Err("a read across the end was not refused");
    }
    for message in [&[][..], &[9; 10], &[1; 200]] {
        let answer = send(DISK, message).and_then(|()| receive(DISK, &mut [0; 8]).map(<[u8]>::len));
        if answer != Ok(0) {
            return Err("a malformed request was not refused");
        }
    }
    let last = read_disk(DISK, capacity - 1, one);
    if last.is_err() || !is_correct(capacity - 1, one) {
        return Err("the last sector was wrong");
    }
    print!("read {capacity} sectors correctly");
    Ok(())
}

fn check_keyboard() -> Result<(), &'static str> {
    print!("waiting for a typed line");
    let mut line = [0; 64];
    let mut length = 0;
    loop {
        let key = read_key(KEYBOARD).map_err(|_| "no keyboard")?;
        match key.character {
            _ if !key.pressed => {}
            0 => {}
            b'\n' => break,
            character => {
                *line.get_mut(length).ok_or("the line was too long")? = character;
                length += 1;
            }
        }
    }
    let line = core::str::from_utf8(&line[..length]).map_err(|_| "not text")?;
    print!("typed '{line}'");
    Ok(())
}
