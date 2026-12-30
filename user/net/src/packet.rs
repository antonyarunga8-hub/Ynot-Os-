//! Building and checking packets. Nothing that arrives is trusted: a parser
//! returns `None` for everything that is not exactly right.

use core::net::Ipv4Addr;
use ynot_abi::devices::MAX_FRAME;

pub type Hardware = [u8; 6];
pub const EVERYONE: Hardware = [0xFF; 6];

pub const ETHERNET: usize = 14;
pub const IP: usize = 20;
pub const UDP: usize = 8;
/// The largest IPv4 packet that fits in a frame.
pub const MAX_PACKET: usize = MAX_FRAME - ETHERNET;

pub const TYPE_IP: u16 = 0x0800;
pub const TYPE_ARP: u16 = 0x0806;
pub const PROTOCOL_ICMP: u8 = 1;
pub const PROTOCOL_UDP: u8 = 17;

/// Bytes under construction. Callers never put in more than fits.
#[derive(Clone, Copy, Debug)]
pub struct Buffer {
    bytes: [u8; MAX_FRAME],
    length: usize,
}

impl Buffer {
    pub fn new(parts: &[&[u8]]) -> Self {
        let mut buffer = Self {
            bytes: [0; MAX_FRAME],
            length: 0,
        };
        for part in parts {
            let end = buffer.length + part.len();
            buffer.bytes[buffer.length..end].copy_from_slice(part);
            buffer.length = end;
        }
        buffer
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }

    fn set(&mut self, at: usize, value: u16) {
        self.bytes[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
}

pub fn word(bytes: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([bytes[at], bytes[at + 1]])
}

fn address(bytes: &[u8], at: usize) -> Ipv4Addr {
    Ipv4Addr::new(bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3])
}

fn hardware(bytes: &[u8], at: usize) -> Hardware {
    core::array::from_fn(|index| bytes[at + index])
}

/// The Internet checksum. Every part but the last must have an even length. Is
/// zero for data that includes its own correct checksum.
fn checksum(parts: &[&[u8]]) -> u16 {
    let mut sum = 0u32;
    for part in parts {
        for pair in part.chunks(2) {
            sum += (pair[0] as u32) << 8 | *pair.get(1).unwrap_or(&0) as u32;
        }
    }
    while sum > 0xFFFF {
        sum = (sum & 0xFFFF) + (sum >> 16);
    }
    !(sum as u16)
}

pub struct Frame<'a> {
    pub to: Hardware,
    pub from: Hardware,
    pub kind: u16,
    /// Can be longer than what it holds, because short frames are padded.
    pub payload: &'a [u8],
}

impl<'a> Frame<'a> {
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let (header, payload) = bytes.split_at_checked(ETHERNET)?;
        Some(Self {
            to: hardware(header, 0),
            from: hardware(header, 6),
            kind: word(header, 12),
            payload,
        })
    }

    pub fn build(&self) -> Buffer {
        Buffer::new(&[&self.to, &self.from, &self.kind.to_be_bytes(), self.payload])
    }
}

/// Asks who has an address, or answers that.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arp {
    pub is_answer: bool,
    pub from: (Hardware, Ipv4Addr),
    pub to: (Hardware, Ipv4Addr),
}

impl Arp {
    /// For Ethernet and IPv4.
    const KIND: [u8; 6] = [0, 1, 8, 0, 6, 4];

    pub fn parse(payload: &[u8]) -> Option<Self> {
        let message = payload.get(..28)?;
        let is_answer = match word(message, 6) {
            1 => false,
            2 => true,
            _ => return None,
        };
        message.starts_with(&Self::KIND).then(|| Self {
            is_answer,
            from: (hardware(message, 8), address(message, 14)),
            to: (hardware(message, 18), address(message, 24)),
        })
    }

    pub fn build(&self) -> Buffer {
        Buffer::new(&[
            &Self::KIND,
            &[0, 1 + self.is_answer as u8],
            &self.from.0,
            &self.from.1.octets(),
            &self.to.0,
            &self.to.1.octets(),
        ])
    }
}

pub struct Packet<'a> {
    pub from: Ipv4Addr,
    pub to: Ipv4Addr,
    pub protocol: u8,
    pub payload: &'a [u8],
}

impl<'a> Packet<'a> {
    /// Fragments are refused, because nothing puts them together again.
    pub fn parse(bytes: &'a [u8]) -> Option<Self> {
        let first = *bytes.first()?;
        let header = bytes.get(..(first & 0xF) as usize * 4)?;
        let is_fragment = |header: &[u8]| word(header, 6) & 0x3FFF != 0;
        if first >> 4 != 4 || header.len() < IP || checksum(&[header]) != 0 || is_fragment(header) {
            return None;
        }
        Some(Self {
            from: address(header, 12),
            to: address(header, 16),
            protocol: header[9],
            payload: bytes.get(header.len()..word(header, 2) as usize)?,
        })
    }

    /// The payload must fit.
    pub fn build(&self, identification: u16) -> Buffer {
        let length = (IP + self.payload.len()) as u16;
        let [high, low] = length.to_be_bytes();
        let [id_high, id_low] = identification.to_be_bytes();
        // Version and header length, then 64 machines at most on the way.
        let start = [
            0x45,
            0,
            high,
            low,
            id_high,
            id_low,
            0,
            0,
            64,
            self.protocol,
            0,
            0,
        ];
        let addresses = [self.from.octets(), self.to.octets()];
        let mut buffer = Buffer::new(&[&start, addresses.as_flattened(), self.payload]);
        buffer.set(10, checksum(&[&buffer.bytes[..IP]]));
        buffer
    }
}

/// "Are you there?" and its answer, which repeats everything.
pub struct Echo<'a> {
    pub is_answer: bool,
    /// An identifier and a sequence number, then anything.
    pub contents: &'a [u8],
}

impl<'a> Echo<'a> {
    pub fn parse(payload: &'a [u8]) -> Option<Self> {
        let (header, contents) = payload.split_at_checked(4)?;
        let is_answer = match header[..2] {
            [8, 0] => false,
            [0, 0] => true,
            _ => return None,
        };
        (contents.len() >= 4 && checksum(&[payload]) == 0).then_some(Self {
            is_answer,
            contents,
        })
    }

    pub fn build(&self) -> Buffer {
        let kind = if self.is_answer { 0 } else { 8 };
        let mut buffer = Buffer::new(&[&[kind, 0, 0, 0], self.contents]);
        buffer.set(2, checksum(&[buffer.as_bytes()]));
        buffer
    }
}

pub struct Udp<'a> {
    pub from: u16,
    pub to: u16,
    pub data: &'a [u8],
}

impl<'a> Udp<'a> {
    /// What the checksum covers apart from the packet itself.
    fn context(from: Ipv4Addr, to: Ipv4Addr, length: u16) -> [u8; 12] {
        let mut context = [0; 12];
        context[..4].copy_from_slice(&from.octets());
        context[4..8].copy_from_slice(&to.octets());
        context[9] = PROTOCOL_UDP;
        context[10..].copy_from_slice(&length.to_be_bytes());
        context
    }

    pub fn parse(packet: &Packet<'a>) -> Option<Self> {
        let header = packet.payload.get(..UDP)?;
        let length = word(header, 4);
        let whole = packet.payload.get(..length as usize)?;
        let context = Self::context(packet.from, packet.to, length);
        // Zero means that the sender did not calculate one.
        if word(header, 6) != 0 && checksum(&[&context, whole]) != 0 {
            return None;
        }
        Some(Self {
            from: word(header, 0),
            to: word(header, 2),
            data: whole.get(UDP..)?,
        })
    }

    pub fn build(&self, from: Ipv4Addr, to: Ipv4Addr) -> Buffer {
        let length = (UDP + self.data.len()) as u16;
        let numbers = [self.from, self.to, length, 0].map(u16::to_be_bytes);
        let mut buffer = Buffer::new(&[numbers.as_flattened(), self.data]);
        let context = Self::context(from, to, length);
        let sum = checksum(&[&context, buffer.as_bytes()]);
        // Zero would mean that there is none. Both mean the same number.
        buffer.set(6, if sum == 0 { 0xFFFF } else { sum });
        buffer
    }
}
