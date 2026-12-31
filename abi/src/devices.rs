//! What `init` can do with the device handles it gets, as messages on channels.
//!
//! Every handle always exists. If the machine has no such device, its channel
//! is already closed.

/// The handles that `init` starts with.
pub mod init {
    pub const LAUNCHER: u32 = 0;
    pub const KEYBOARD: u32 = 1;
    pub const DISK: u32 = 2;
    pub const SCREEN: u32 = 3;
    pub const NETWORK: u32 = 4;
    /// For pictures. The module `display` describes the messages.
    pub const DISPLAY: u32 = 5;
}

/// What the text screen does with the bytes of a message. It draws printable
/// ASCII, and shows a question mark for everything not listed here.
pub mod screen {
    pub const NEW_LINE: u8 = b'\n';
    /// Removes the last character on this line.
    pub const ERASE: u8 = 0x08;
    /// Clears the screen and starts at the top.
    pub const CLEAR: u8 = 0x0C;
}

/// A key that was pressed or released. The keyboard sends one message for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyEvent {
    /// Position on the keyboard: a PC "set 1" code, without the release bit.
    pub code: u8,
    /// Distinguishes keys that share a code, such as the two Enter keys.
    pub extended: bool,
    pub pressed: bool,
    /// The ASCII character it types on a US keyboard, or zero.
    pub character: u8,
}

impl KeyEvent {
    pub fn encode(self) -> [u8; 3] {
        let flags = self.pressed as u8 | (self.extended as u8) << 1;
        [self.code, flags, self.character]
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        let [code, flags @ 0..=3, character] = *message else {
            return None;
        };
        Some(Self {
            code,
            extended: flags & 2 != 0,
            pressed: flags & 1 != 0,
            character,
        })
    }
}

pub const SECTOR_SIZE: usize = 512;
/// The most that fits in one message.
pub const MAX_SECTORS: u8 = (super::MAX_MESSAGE / SECTOR_SIZE) as u8;

/// The disk answers each request with one message, in order. An empty answer
/// means that the request failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskRequest {
    /// Answered with the number of sectors, as a little-endian `u64`.
    Capacity,
    /// Answered with the contents.
    Read { sector: u64, count: u8 },
}

impl DiskRequest {
    pub fn encode(self) -> [u8; 10] {
        let (kind, count, sector) = match self {
            Self::Capacity => (0, 0, 0),
            Self::Read { sector, count } => (1, count, sector),
        };
        let mut message = [0; 10];
        message[0] = kind;
        message[1] = count;
        message[2..].copy_from_slice(&u64::to_le_bytes(sector));
        message
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        let [kind, count, sector @ ..] = message else {
            return None;
        };
        let sector = u64::from_le_bytes(sector.try_into().ok()?);
        match (*kind, *count) {
            (0, 0) if sector == 0 => Some(Self::Capacity),
            (1, count) if (1..=MAX_SECTORS).contains(&count) => Some(Self::Read { sector, count }),
            _ => None,
        }
    }
}

/// The network card first sends its own address, of six bytes. After that, every
/// message in either direction is one Ethernet frame, without its checksum.
/// Frames are dropped if they are too short or too long, or if the receiver is
/// too slow.
pub const MIN_FRAME: usize = 14;
/// Less than Ethernet's 1514 bytes, because a frame must fit in one message.
pub const MAX_FRAME: usize = super::MAX_MESSAGE;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_events_round_trip() {
        for flags in 0..4 {
            let event = KeyEvent {
                code: 0x1C,
                extended: flags & 1 != 0,
                pressed: flags & 2 != 0,
                character: b'\n',
            };
            assert_eq!(KeyEvent::decode(&event.encode()), Some(event));
        }
        assert_eq!(KeyEvent::decode(&[1, 4, 0]), None);
        assert_eq!(KeyEvent::decode(&[1, 0]), None);
    }

    #[test]
    fn disk_requests_round_trip_and_bad_ones_are_refused() {
        let read = |sector, count| DiskRequest::Read { sector, count };
        for request in [DiskRequest::Capacity, read(u64::MAX, 1), read(7, 2)] {
            assert_eq!(DiskRequest::decode(&request.encode()), Some(request));
        }
        for request in [read(0, 0), read(0, MAX_SECTORS + 1), read(0, 255)] {
            assert_eq!(DiskRequest::decode(&request.encode()), None);
        }
        let good = read(1, 1).encode();
        for length in 0..good.len() {
            assert_eq!(DiskRequest::decode(&good[..length]), None);
        }
        assert_eq!(DiskRequest::decode(&[9; 10]), None);
        assert_eq!(DiskRequest::decode(&[1; 11]), None);
    }
}
