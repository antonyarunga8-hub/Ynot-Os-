//! Replaces `init` in a test image. Uses the file service as many clients would,
//! good and bad, on a volume that `tools/ynot.py` prepared.
#![no_std]
#![no_main]

use ynot_programs::check_files;
use ynot_user::abi::devices::init;
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::{Error, ExitStatus, MAX_MESSAGE};
use ynot_user::files::{entry, info, mount, open, read, read_start};
use ynot_user::{Handle, channel, close, print, receive, send, send_handle, start, wait};

ynot_user::program!(main);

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
    programs(root)?;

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
    const NAMES: [(&str, Kind); 3] = [
        ("damaged", Kind::File),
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

/// Several programs read at once, each with its own channel.
fn programs(root: Handle) -> Outcome {
    let begin = || {
        let directory = open(root, "sizes").map_err(|_| "sizes did not open")?;
        start(LAUNCHER, "reader", Some(directory)).map_err(|_| "no reader")
    };
    let readers = [begin()?, begin()?, begin()?, begin()?];
    for reader in readers {
        if wait(reader) != Ok(ExitStatus::Exited(0)) {
            return Err("a reader failed");
        }
    }
    Ok(())
}
