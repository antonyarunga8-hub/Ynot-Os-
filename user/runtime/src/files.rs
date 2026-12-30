//! Safe access to the file service. A handle to it stands for one file or
//! directory, and closing the handle is all that ends its use.

use crate::{Handle, close, receive_handle, send, send_handle};
use ynot_abi::MAX_MESSAGE;
use ynot_abi::files::{FileError, FileRequest, Info, MAX_FILE_NAME, MAX_READ, MAX_REQUEST};

/// Waits for an answer and returns what follows its status.
fn answer(
    service: Handle,
    buffer: &mut [u8; MAX_MESSAGE],
) -> Result<(&[u8], Option<Handle>), FileError> {
    let (message, given) = receive_handle(service, buffer).map_err(|_| FileError::NoAnswer)?;
    match message.split_first() {
        Some((0, rest)) => Ok((rest, given)),
        Some((code, _)) => Err(FileError::from_code(*code)),
        None => Err(FileError::NoAnswer),
    }
}

fn ask<'a>(
    service: Handle,
    request: FileRequest<'_>,
    buffer: &'a mut [u8; MAX_MESSAGE],
) -> Result<(&'a [u8], Option<Handle>), FileError> {
    let mut encoded = [0; MAX_REQUEST];
    let message = request.encode(&mut encoded).ok_or(FileError::BadRequest)?;
    send(service, message).map_err(|_| FileError::NoAnswer)?;
    answer(service, buffer)
}

/// Gives a newly started service its disk. `service` then stands for the root.
pub fn mount(service: Handle, disk: Handle) -> Result<(), FileError> {
    send_handle(service, b"", disk).map_err(|_| FileError::NoAnswer)?;
    answer(service, &mut [0; MAX_MESSAGE]).map(drop)
}

pub fn info(node: Handle) -> Result<Info, FileError> {
    let mut buffer = [0; MAX_MESSAGE];
    let (message, _) = ask(node, FileRequest::Info, &mut buffer)?;
    match Info::decode(message) {
        Some((info, [])) => Ok(info),
        _ => Err(FileError::NoAnswer),
    }
}

/// Fills `buffer` from `offset`. Returns how much was read, which is less than
/// its length only at the end of the file.
pub fn read(file: Handle, offset: u64, buffer: &mut [u8]) -> Result<usize, FileError> {
    let mut done = 0;
    while done < buffer.len() {
        let wanted = (buffer.len() - done).min(MAX_READ);
        let request = FileRequest::Read {
            offset: offset.saturating_add(done as u64),
            length: wanted as u16,
        };
        let mut message = [0; MAX_MESSAGE];
        let (data, _) = ask(file, request, &mut message)?;
        let target = buffer.get_mut(done..done + data.len());
        target.ok_or(FileError::NoAnswer)?.copy_from_slice(data);
        done += data.len();
        if data.len() < wanted {
            break;
        }
    }
    Ok(done)
}

/// Describes an entry of a directory, and returns the part of `name` that holds
/// its name.
pub fn entry(
    directory: Handle,
    index: u64,
    name: &mut [u8; MAX_FILE_NAME],
) -> Result<(Info, &str), FileError> {
    let mut buffer = [0; MAX_MESSAGE];
    let (message, _) = ask(directory, FileRequest::Entry { index }, &mut buffer)?;
    let (info, found) = Info::decode(message).ok_or(FileError::NoAnswer)?;
    let name = name.get_mut(..found.len()).ok_or(FileError::NoAnswer)?;
    name.copy_from_slice(found);
    let name = core::str::from_utf8(name).map_err(|_| FileError::NoAnswer)?;
    Ok((info, name))
}

/// Opens what `path` leads to from a directory. The empty path gives another
/// handle for the same directory.
pub fn open(directory: Handle, path: &str) -> Result<Handle, FileError> {
    let path = path.as_bytes();
    let mut buffer = [0; MAX_MESSAGE];
    let (_, given) = ask(directory, FileRequest::Open { path }, &mut buffer)?;
    given.ok_or(FileError::NoAnswer)
}

/// Opens a file, reads its start and closes it.
pub fn read_start(directory: Handle, path: &str, buffer: &mut [u8]) -> Result<usize, FileError> {
    let file = open(directory, path)?;
    let length = read(file, 0, buffer);
    close(file).map_err(|_| FileError::NoAnswer)?;
    length
}
