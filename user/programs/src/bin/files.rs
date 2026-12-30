//! The file service. Gets a disk in its first message, then serves the volume on
//! it until every client has gone. `ynot_abi::files` describes the messages.
//!
//! Clients are not trusted. The service never waits for one of them, and drops
//! any that does not read its answers.
#![no_std]
#![no_main]

use ynot_fs::{Node, Volume};
use ynot_user::abi::MAX_MESSAGE;
use ynot_user::abi::devices::SECTOR_SIZE;
use ynot_user::abi::files::{FileError, FileRequest, Info, MAX_READ};
use ynot_user::devices::{disk_capacity, read_disk};
use ynot_user::{Handle, channel, close, poll, receive, receive_handle, try_send};

ynot_user::program!(main);

/// Leaves room in the handle table for the disk and for a client being added.
const MAX_CLIENTS: usize = 60;

struct Disk {
    handle: Handle,
    sectors: u64,
}

impl ynot_fs::Disk for Disk {
    fn sectors(&self) -> u64 {
        self.sectors
    }

    fn read(&mut self, sector: u64, data: &mut [u8; SECTOR_SIZE]) -> Result<(), FileError> {
        read_disk(self.handle, sector, data).map_err(|_| FileError::Unreadable)
    }
}

fn main(first: Option<Handle>) -> u32 {
    let Some(first) = first else {
        return 1;
    };
    let Ok((_, Some(disk))) = receive_handle(first, &mut [0; MAX_MESSAGE]) else {
        return 2;
    };
    match open(disk) {
        Ok(volume) => {
            if try_send(first, &[0], None).is_ok() {
                Service::new(volume, first).run();
            }
        }
        // Whoever started the service decides what this means.
        Err(error) => drop(try_send(first, &[error as u8], None)),
    }
    0
}

fn open(handle: Handle) -> Result<Volume<Disk>, FileError> {
    let sectors = disk_capacity(handle).map_err(|_| FileError::Unreadable)?;
    Volume::open(Disk { handle, sectors })
}

struct Service {
    volume: Volume<Disk>,
    clients: [Handle; MAX_CLIENTS],
    /// What the client at the same position can use.
    nodes: [Node; MAX_CLIENTS],
    count: usize,
}

/// The client is gone or misbehaved.
struct Drop;

impl Service {
    fn new(volume: Volume<Disk>, first: Handle) -> Self {
        Self {
            clients: [first; MAX_CLIENTS],
            nodes: [volume.root(); MAX_CLIENTS],
            volume,
            count: 1,
        }
    }

    fn run(&mut self) {
        while self.count > 0 {
            let Ok(ready) = poll(&self.clients[..self.count]) else {
                return;
            };
            // Backwards, because removing a client moves the last one into its
            // place. Each gets one answer in a round.
            for index in (0..self.count).rev() {
                if ready & 1 << index != 0 && self.serve(index).is_err() {
                    self.remove(index);
                }
            }
        }
    }

    fn remove(&mut self, index: usize) {
        let _ = close(self.clients[index]);
        self.count -= 1;
        self.clients[index] = self.clients[self.count];
        self.nodes[index] = self.nodes[self.count];
    }

    fn serve(&mut self, index: usize) -> Result<(), Drop> {
        let (client, node) = (self.clients[index], self.nodes[index]);
        let mut buffer = [0; MAX_MESSAGE];
        let message = receive(client, &mut buffer).map_err(|_| Drop)?;
        // A status, then up to `MAX_READ` bytes.
        let mut answer = [0; 1 + MAX_READ];
        let result = match FileRequest::decode(message) {
            Some(FileRequest::Open { path }) => match self.open(client, node, path) {
                Ok(sent) => return sent,
                Err(error) => Err(error),
            },
            Some(request) => self.answer(node, request, &mut answer[1..]),
            None => Err(FileError::BadRequest),
        };
        let length = result.unwrap_or_else(|error| {
            answer[0] = error as u8;
            0
        });
        try_send(client, &answer[..1 + length], None).map_err(|_| Drop)
    }

    /// Writes the answer to `buffer` and returns its length.
    fn answer(
        &mut self,
        node: Node,
        request: FileRequest<'_>,
        buffer: &mut [u8],
    ) -> Result<usize, FileError> {
        let describe = |node: Node| {
            let (kind, length) = (node.kind, node.length());
            Info { kind, length }.encode()
        };
        match request {
            FileRequest::Info => {
                buffer[..Info::SIZE].copy_from_slice(&describe(node));
                Ok(Info::SIZE)
            }
            FileRequest::Read { offset, length } => {
                let target = &mut buffer[..length as usize];
                self.volume.read(node, offset, target)
            }
            FileRequest::Entry { index } => {
                let entry = self.volume.entry(node, index)?;
                let end = Info::SIZE + entry.name().len();
                buffer[..Info::SIZE].copy_from_slice(&describe(entry.node));
                buffer[Info::SIZE..end].copy_from_slice(entry.name());
                Ok(end)
            }
            // Handled by the caller, because its answer carries a handle.
            FileRequest::Open { .. } => Err(FileError::BadRequest),
        }
    }

    /// Makes a channel for what the path leads to, and sends one end of it.
    fn open(
        &mut self,
        client: Handle,
        from: Node,
        path: &[u8],
    ) -> Result<Result<(), Drop>, FileError> {
        let node = self.volume.find(from, path)?;
        if self.count == MAX_CLIENTS {
            return Err(FileError::TooMany);
        }
        // Made here and not by the client, which could keep both ends of one
        // here for good, or have the service answer itself.
        let (ours, theirs) = channel().map_err(|_| FileError::TooMany)?;
        if try_send(client, &[0], Some(theirs)).is_err() {
            let _ = close(ours);
            let _ = close(theirs);
            return Ok(Err(Drop));
        }
        self.clients[self.count] = ours;
        self.nodes[self.count] = node;
        self.count += 1;
        Ok(Ok(()))
    }
}
