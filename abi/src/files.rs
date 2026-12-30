//! What a program can ask the file service.
//!
//! A channel to the service stands for one file or directory. The service
//! answers each request with one message, in order: a status byte, zero for
//! success or a [`FileError`], and then what the request describes. It drops a
//! client that does not read its answers.
//!
//! The first message to the service is different: it carries the disk. The
//! service answers with a status, and that channel then stands for the root.

pub const MAX_FILE_NAME: usize = 40;
pub const MAX_PATH: usize = 255;
/// The most that one [`FileRequest::Read`] returns: the contents of two sectors.
pub const MAX_READ: usize = 1016;
/// Large enough for any request.
pub const MAX_REQUEST: usize = 1 + MAX_PATH;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Kind {
    File = 1,
    Directory = 2,
}

impl Kind {
    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::File),
            2 => Some(Self::Directory),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum FileError {
    NotFound = 1,
    /// Works only for files, or only for directories.
    WrongKind = 2,
    BadRequest = 3,
    /// The volume's contents are not what was written.
    Damaged = 4,
    /// The service has too many channels open.
    TooMany = 5,
    /// The disk is missing or failed.
    Unreadable = 6,
    /// The disk holds something else.
    NotAVolume = 7,
    /// The service is gone, or its answer made no sense. It never sends this.
    NoAnswer = 8,
}

impl FileError {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::NotFound,
            2 => Self::WrongKind,
            3 => Self::BadRequest,
            4 => Self::Damaged,
            5 => Self::TooMany,
            6 => Self::Unreadable,
            7 => Self::NotAVolume,
            _ => Self::NoAnswer,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileRequest<'a> {
    /// Answered with an encoded [`Info`].
    Info,
    /// Answered with contents: less than asked for only at the end of the file.
    Read { offset: u64, length: u16 },
    /// Answered with the [`Info`] of an entry in this directory, then its name.
    /// Fails with [`FileError::NotFound`] after the last one.
    Entry { index: u64 },
    /// Answered with a new channel, for what the path leads to from here. Names
    /// are separated by `/`. The empty path is this directory itself.
    Open { path: &'a [u8] },
}

impl<'a> FileRequest<'a> {
    /// `None` if the path is too long.
    pub fn encode(self, buffer: &mut [u8; MAX_REQUEST]) -> Option<&[u8]> {
        let length = match self {
            Self::Info => {
                buffer[0] = 1;
                1
            }
            Self::Read { offset, length } => {
                buffer[0] = 2;
                buffer[1..9].copy_from_slice(&offset.to_le_bytes());
                buffer[9..11].copy_from_slice(&length.to_le_bytes());
                11
            }
            Self::Entry { index } => {
                buffer[0] = 3;
                buffer[1..9].copy_from_slice(&index.to_le_bytes());
                9
            }
            Self::Open { path } => {
                buffer[0] = 4;
                buffer.get_mut(1..1 + path.len())?.copy_from_slice(path);
                1 + path.len()
            }
        };
        Some(&buffer[..length])
    }

    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let (kind, rest) = message.split_first()?;
        match kind {
            1 if rest.is_empty() => Some(Self::Info),
            2 => {
                let (offset, length) = rest.split_at_checked(8)?;
                let length = u16::from_le_bytes(length.try_into().ok()?);
                (length as usize <= MAX_READ).then_some(Self::Read {
                    offset: u64::from_le_bytes(offset.try_into().ok()?),
                    length,
                })
            }
            3 => Some(Self::Entry {
                index: u64::from_le_bytes(rest.try_into().ok()?),
            }),
            4 if rest.len() <= MAX_PATH => Some(Self::Open { path: rest }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Info {
    pub kind: Kind,
    /// Bytes in a file, or entries in a directory.
    pub length: u64,
}

impl Info {
    pub const SIZE: usize = 9;

    pub fn encode(self) -> [u8; Self::SIZE] {
        let mut message = [self.kind as u8; Self::SIZE];
        message[1..].copy_from_slice(&self.length.to_le_bytes());
        message
    }

    /// Returns what follows it too.
    pub fn decode(message: &[u8]) -> Option<(Self, &[u8])> {
        let (info, rest) = message.split_at_checked(Self::SIZE)?;
        let kind = Kind::from_code(info[0])?;
        let length = u64::from_le_bytes(info[1..].try_into().ok()?);
        Some((Self { kind, length }, rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_round_trip() {
        for request in [
            FileRequest::Info,
            FileRequest::Read {
                offset: u64::MAX,
                length: MAX_READ as u16,
            },
            FileRequest::Entry { index: 7 },
            FileRequest::Open { path: b"" },
            FileRequest::Open {
                path: &[b'x'; MAX_PATH],
            },
        ] {
            let mut buffer = [0; MAX_REQUEST];
            let message = request.encode(&mut buffer).unwrap();
            assert_eq!(FileRequest::decode(message), Some(request));
        }
        let path = &[b'x'; MAX_PATH + 1];
        assert_eq!(
            FileRequest::Open { path }.encode(&mut [0; MAX_REQUEST]),
            None
        );
    }

    #[test]
    fn bad_requests_are_refused() {
        let mut long = [0; 11];
        long[0] = 2;
        long[9..].copy_from_slice(&(MAX_READ as u16 + 1).to_le_bytes());
        for message in [
            &[][..],
            &[0],
            &[9, 9],
            &[1, 0],
            &[2; 10],
            &[2; 12],
            &long,
            &[3; 8],
            &[3; 10],
            &[4; MAX_REQUEST + 1],
        ] {
            assert_eq!(FileRequest::decode(message), None, "{message:?}");
        }
    }

    #[test]
    fn information_and_errors_round_trip() {
        let info = Info {
            kind: Kind::Directory,
            length: 1 << 40,
        };
        let mut message = info.encode().to_vec();
        message.extend(b"name");
        assert_eq!(Info::decode(&message), Some((info, &b"name"[..])));
        assert_eq!(Info::decode(&message[..8]), None);
        assert_eq!(Info::decode(&[7; 9]), None);
        for code in 1..=8 {
            assert_eq!(FileError::from_code(code) as u8, code);
        }
    }
}
