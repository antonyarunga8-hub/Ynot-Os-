//! Replaces `init` in a test image. Uses the file service as many clients would,
//! good and bad, on a volume that `tools/ynot.py` prepared.
#![no_std]
#![no_main]

use core::ptr::addr_of_mut;
use ynot_programs::check_files;
use ynot_user::abi::devices::init;
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::{Error, ExitStatus, MAX_MESSAGE, MAX_PROGRAM, call};
use ynot_user::files::{entry, info, load_program, mount, open, read, read_start, read_whole};
use ynot_user::{
    Handle, channel, close, load, print, raw_call, receive, send, send_handle, start, wait,
};

ynot_user::program!(main);

/// Holds program files. Too large for the stack.
static mut PROGRAM: [u8; 256 << 10] = [0; 256 << 10];

const LAUNCHER: Handle = Handle(init::LAUNCHER);

type Outcome = Result<(), &'static str>;

fn main(_: Option<Handle>) -> u32 {
    match run() {
        Ok(()) => {
            print!("storage test passed");
            0
        }
        Err(problem) => {
            print!("STORAGE FAILED: {problem}");
            1
        }
    }
}

fn run() -> Outcome {
    let (root, theirs) = channel().map_err(|_| "no channel")?;
    let service = start(LAUNCHER, "files", Some(theirs)).map_err(|_| "no service")?;
    mount(root, Handle(init::DISK)).map_err(|_| "the volume was not accepted")?;
    // It moved to the service.
    if close(Handle(init::DISK)) != Err(Error::BadHandle) {
        return Err("the disk is still here");
    }

    contents(root)?;
    confinement(root)?;
    damage(root)?;
    bad_requests(root)?;
    silent_client(root)?;
    many_clients(root)?;
    // SAFETY: this program has one thread, and this is the only reference.
    let buffer = unsafe { &mut *addr_of_mut!(PROGRAM) };
    programs(root, buffer)?;
    bad_programs(root, buffer)?;
    // Memory is available again.
    programs(root, buffer)?;

    // Still in order after all that, and ends once nobody uses it.
    contents(root)?;
    close(root).map_err(|_| "the root did not close")?;
    if wait(service) != Ok(ExitStatus::Exited(0)) {
        return Err("the service did not end");
    }
    Ok(())
}

fn expect(what: Result<Handle, FileError>, error: FileError, problem: &'static str) -> Outcome {
    match what {
        Err(found) if found == error => Ok(()),
        _ => Err(problem),
    }
}

fn contents(root: Handle) -> Outcome {
    const NAMES: [(&str, Kind); 4] = [
        ("damaged", Kind::File),
        ("programs", Kind::Directory),
        ("sizes", Kind::Directory),
        ("text", Kind::Directory),
    ];
    let mut name = [0; MAX_FILE_NAME];
    for (index, expected) in (0..).zip(NAMES) {
        match entry(root, index, &mut name) {
            Ok((info, name)) if (name, info.kind) == expected => {}
            _ => return Err("the root was listed wrongly"),
        }
    }
    if entry(root, NAMES.len() as u64, &mut name) != Err(FileError::NotFound) {
        return Err("the root has too many entries");
    }
    let sizes = open(root, "sizes").map_err(|_| "sizes did not open")?;
    check_files(sizes)?;
    close(sizes).map_err(|_| "sizes did not close")?;

    let mut buffer = [0; 32];
    let length = read_start(root, "text/a/b/hello.txt", &mut buffer);
    if length.map(|length| &buffer[..length]) != Ok(&b"hello"[..]) {
        return Err("a nested file was wrong");
    }
    Ok(())
}

/// A program that is given a directory reaches nothing outside it.
fn confinement(root: Handle) -> Outcome {
    let sizes = open(root, "sizes").map_err(|_| "sizes did not open")?;
    for path in [
        "..",
        "../damaged",
        ".",
        "/",
        "/damaged",
        "damaged",
        "../sizes",
    ] {
        expect(open(sizes, path), FileError::NotFound, "a path led out")?;
    }
    let file = open(sizes, "1").map_err(|_| "a file did not open")?;
    expect(open(file, "x"), FileError::WrongKind, "a file has contents")?;
    if read(root, 0, &mut [0; 8]) != Err(FileError::WrongKind) {
        return Err("a directory was read as a file");
    }
    // Another handle for the same place works after the first is closed.
    let again = open(sizes, "").map_err(|_| "no second handle")?;
    let closed = close(sizes).and_then(|()| close(file));
    if closed.is_err() || info(again).map(|i| i.kind) != Ok(Kind::Directory) {
        return Err("the second handle did not work");
    }
    close(again).map_err(|_| "a handle did not close")
}

/// One sector of this file was changed after the volume was written.
fn damage(root: Handle) -> Outcome {
    let file = open(root, "damaged").map_err(|_| "damaged did not open")?;
    let mut buffer = [0; 508];
    if read(file, 0, &mut buffer) != Ok(508) || buffer != [b'D'; 508] {
        return Err("the undamaged part was wrong");
    }
    if read(file, 508, &mut buffer) != Err(FileError::Damaged) {
        return Err("damage was not noticed");
    }
    close(file).map_err(|_| "damaged did not close")
}

fn bad_requests(root: Handle) -> Outcome {
    let mut buffer = [0; MAX_MESSAGE];
    for request in [&[][..], &[0], &[99; 1024], &[2; 10], &[3], &[4; 300]] {
        let answer = send(root, request).and_then(|()| receive(root, &mut buffer));
        if answer != Ok(&[FileError::BadRequest as u8]) {
            return Err("a bad request was not refused");
        }
    }
    // Handles that nobody asked for must not pile up. The service can hold 128.
    for _ in 0..200 {
        let (kept, given) = channel().map_err(|_| "no channel")?;
        let sent = send_handle(root, &[1], given);
        let answer = sent.and_then(|()| receive(root, &mut buffer).map(<[u8]>::len));
        if answer != Ok(10) || receive(kept, &mut [0; 8]) != Err(Error::Closed) {
            return Err("an unwanted handle was not closed");
        }
        close(kept).map_err(|_| "a handle did not close")?;
    }
    Ok(())
}

/// Asks without reading the answers. The service must drop this client, and
/// carry on with the others.
fn silent_client(root: Handle) -> Outcome {
    let silent = open(root, "sizes").map_err(|_| "sizes did not open")?;
    for sent in 0.. {
        match send(silent, &[1]) {
            Err(Error::Closed) => break,
            Ok(()) if sent < 100 => {}
            _ => return Err("a silent client was not dropped"),
        }
    }
    info(root).map_err(|_| "a silent client disturbed another")?;
    close(silent).map_err(|_| "a handle did not close")
}

fn many_clients(root: Handle) -> Outcome {
    let mut open_files = [None; 100];
    let mut count = 0;
    let error = loop {
        match open(root, "sizes/509") {
            Ok(file) => open_files[count] = Some(file),
            Err(error) => break error,
        }
        count += 1;
    };
    if error != FileError::TooMany || count < 50 {
        return Err("the client limit did not apply");
    }
    for file in open_files.into_iter().flatten() {
        if info(file).map(|i| i.length) != Ok(509) || close(file).is_err() {
            return Err("one of many clients got a wrong answer");
        }
    }
    let again = open(root, "sizes").map_err(|_| "there was no room afterwards")?;
    close(again).map_err(|_| "a handle did not close")
}

/// Several programs, loaded from the volume, read it at once. Each has its own
/// channel.
fn programs(root: Handle, buffer: &mut [u8]) -> Outcome {
    let mut begin = || {
        let directory = open(root, "sizes").map_err(|_| "sizes did not open")?;
        load_program(
            LAUNCHER,
            root,
            "programs/reader",
            "reader",
            buffer,
            directory,
        )
        .map_err(|_| "a reader was not loaded")
    };
    let readers = [begin()?, begin()?, begin()?, begin()?];
    for reader in readers {
        if wait(reader) != Ok(ExitStatus::Exited(0)) || close(reader).is_err() {
            return Err("a reader failed");
        }
    }
    Ok(())
}

// Offsets in a program file, which starts with an ELF header and a table with
// an entry for each of up to three segments.
const TABLE: usize = 64;
const TABLE_ENTRY: usize = 56;
const TABLE_END: usize = TABLE + 3 * TABLE_ENTRY;
const FLAGS: usize = 4;
const ADDRESS: usize = 16;
const MEMORY_SIZE: usize = 40;

/// Program files that must not start, or must not harm anything if they do.
fn bad_programs(root: Handle, buffer: &mut [u8]) -> Outcome {
    let length = read_whole(root, "programs/echo", buffer)
        .map_err(|_| "echo could not be read")?
        .len();
    let file = &mut buffer[..length];

    for size in (0..TABLE_END).chain((TABLE_END..length / 2).step_by(997)) {
        if load(LAUNCHER, "short", &file[..size], None) != Err(Error::BadProgram) {
            return Err("an incomplete program was accepted");
        }
    }
    // Some of these are harmless and start. Without a handle, echo ends at once.
    for position in 0..TABLE_END {
        file[position] ^= 0xFF;
        match load(LAUNCHER, "damaged", file, None) {
            Ok(process) => {
                let ended = wait(process).and_then(|_| close(process));
                ended.map_err(|_| "a damaged program did not end")?;
            }
            Err(Error::BadProgram) => {}
            Err(_) => return Err("a damaged program gave the wrong error"),
        }
        file[position] ^= 0xFF;
    }
    // In the kernel's half of memory, then writable and executable at once.
    for (offset, value) in [(ADDRESS + 7, 0xFF), (FLAGS, 7)] {
        let old = core::mem::replace(&mut file[TABLE + offset], value);
        if load(LAUNCHER, "hostile", file, None) != Err(Error::BadProgram) {
            return Err("a hostile program was accepted");
        }
        file[TABLE + offset] = old;
    }

    let refused = |name: &str, file: &[u8], error| load(LAUNCHER, name, file, None) == Err(error);
    // SAFETY: never read. The kernel must refuse these addresses.
    let kernel = unsafe { core::slice::from_raw_parts(0x7FFF_FFF0_0000 as *const u8, 4096) };
    if !refused("", file, Error::BadProgram)
        || !refused("a\nb", file, Error::BadProgram)
        || !refused("seventeen-letters", file, Error::TooLong)
        || !refused("outside", kernel, Error::BadAddress)
        || load(root, "echo", file, None) != Err(Error::BadHandle)
    {
        return Err("a bad call was not refused");
    }
    let good = file.as_ptr() as u64;
    let descriptions = [
        ([good, 4, good, MAX_PROGRAM as u64 + 1], Error::TooLong),
        ([good, 4, good, u64::MAX], Error::TooLong),
        ([1 << 63, 4, good, 4], Error::BadAddress),
    ];
    for (description, error) in descriptions {
        let address = description.as_ptr() as u64;
        // SAFETY: the kernel only reads, and checks what it reads.
        let (status, _) = unsafe { raw_call(call::LOAD, [LAUNCHER.0 as u64, address, 0, 0]) };
        if status != error as u64 {
            return Err("a bad description was not refused");
        }
    }
    // SAFETY: as above.
    let (status, _) = unsafe { raw_call(call::LOAD, [LAUNCHER.0 as u64, 1 << 63, 0, 0]) };
    if status != Error::BadAddress as u64 {
        return Err("a description outside the program was accepted");
    }
    hungry_programs(file)
}

/// Programs that claim a lot of memory are refused before the kernel runs out.
fn hungry_programs(file: &mut [u8]) -> Outcome {
    let size_field = |entry: usize| TABLE + entry * TABLE_ENTRY + MEMORY_SIZE;
    let last = (0..3).rev().find(|entry| {
        let field = &file[size_field(*entry)..][..8];
        field.iter().any(|byte| *byte != 0)
    });
    let field = size_field(last.ok_or("echo has no segments")?);

    let mut running = [None; 40];
    let mut count = 0;
    let mut size = 15u64 << 20;
    let mut claimed = 0;
    // Smaller and smaller, until nothing worth having is left.
    while size > 64 << 10 {
        file[field..field + 8].copy_from_slice(&size.to_le_bytes());
        let (ours, theirs) = channel().map_err(|_| "no channel")?;
        match load(LAUNCHER, "hungry", file, Some(theirs)) {
            Ok(process) => {
                running[count] = Some((ours, process));
                count += 1;
                claimed += size;
            }
            Err(Error::OutOfMemory) => {
                close(theirs).map_err(|_| "a handle did not close")?;
                close(ours).map_err(|_| "a handle did not close")?;
                size /= 2;
            }
            Err(_) => return Err("the memory limit did not apply"),
        }
    }
    // The machine has 256 MiB, of which the kernel's heap may need 64.
    if !(100 << 20..190 << 20).contains(&claimed) {
        print!("claimed {} KiB", claimed >> 10);
        return Err("programs could claim too much or too little memory");
    }
    kernel_still_has_memory()?;
    for (channel, process) in running.into_iter().flatten() {
        let ended = close(channel).and_then(|()| wait(process));
        if ended != Ok(ExitStatus::Exited(0)) || close(process).is_err() {
            return Err("a hungry program did not end");
        }
    }
    Ok(())
}

/// Makes the kernel store hundreds of messages, which it needs memory for.
fn kernel_still_has_memory() -> Outcome {
    let mut channels = [None; 60];
    let mut count = 0;
    while count < channels.len() {
        match channel() {
            Ok(ends) => channels[count] = Some(ends),
            Err(_) => break,
        }
        count += 1;
    }
    if count < 20 {
        return Err("there were too few handles left");
    }
    for (a, b) in channels.into_iter().flatten() {
        for _ in 0..4 {
            let sent = send(a, &[1; MAX_MESSAGE]).and_then(|()| send(b, &[2; MAX_MESSAGE]));
            sent.map_err(|_| "a message was not sent")?;
        }
    }
    for (a, b) in channels.into_iter().flatten() {
        let closed = close(a).and_then(|()| close(b));
        closed.map_err(|_| "a handle did not close")?;
    }
    Ok(())
}
