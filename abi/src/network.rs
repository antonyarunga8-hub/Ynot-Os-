//! Messages between the network service and its clients.
//!
//! A channel to the service is the right to use the network. The service
//! answers each request with one message, in order: zero and what the request
//! describes, or the code of a [`NetworkError`].

use crate::devices::MAX_FRAME;
use core::net::Ipv4Addr;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NetworkRequest {
    /// Answered with a [`Status`].
    Status,
    /// Answered with the milliseconds until a machine replied, as a
    /// little-endian `u32`.
    Ping { address: Ipv4Addr },
    /// Opens a UDP port, or any free one for zero. Answered with its number, as
    /// a little-endian `u16`, and a handle to a channel. Every message on that
    /// channel, in both directions, is one [`Datagram`]. The port is free again
    /// once the channel closes.
    Open { port: u16 },
}

pub const MAX_REQUEST: usize = 5;

impl NetworkRequest {
    /// Returns the part of `buffer` that holds the message.
    pub fn encode(self, buffer: &mut [u8; MAX_REQUEST]) -> &[u8] {
        let length = match self {
            Self::Status => {
                buffer[0] = 1;
                1
            }
            Self::Ping { address } => {
                buffer[0] = 2;
                buffer[1..].copy_from_slice(&address.octets());
                5
            }
            Self::Open { port } => {
                buffer[0] = 3;
                buffer[1..3].copy_from_slice(&port.to_le_bytes());
                3
            }
        };
        &buffer[..length]
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        match *message {
            [1] => Some(Self::Status),
            [2, a, b, c, d] => Some(Self::Ping {
                address: Ipv4Addr::new(a, b, c, d),
            }),
            [3, low, high] => Some(Self::Open {
                port: u16::from_le_bytes([low, high]),
            }),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    /// The card's own address.
    pub hardware: [u8; 6],
    /// `None` until the network has assigned an address.
    pub address: Option<Ipv4Addr>,
    /// How many leading bits of the address are the same on the local network.
    pub prefix: u8,
    /// The machine that leads to other networks.
    pub gateway: Option<Ipv4Addr>,
}

impl Status {
    pub const SIZE: usize = 15;

    pub fn encode(self) -> [u8; Self::SIZE] {
        // Neither can be this address, so it stands for none.
        let octets = |a: Option<Ipv4Addr>| a.unwrap_or(Ipv4Addr::UNSPECIFIED).octets();
        let mut message = [0; Self::SIZE];
        message[..6].copy_from_slice(&self.hardware);
        message[6..10].copy_from_slice(&octets(self.address));
        message[10] = self.prefix;
        message[11..].copy_from_slice(&octets(self.gateway));
        message
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        let message: &[u8; Self::SIZE] = message.try_into().ok()?;
        let [h @ .., a, b, c, d, prefix, e, f, g, i] = *message;
        let some = |address: Ipv4Addr| (!address.is_unspecified()).then_some(address);
        Some(Self {
            hardware: h,
            address: some(Ipv4Addr::new(a, b, c, d)),
            prefix,
            gateway: some(Ipv4Addr::new(e, f, g, i)),
        })
    }
}

/// Data from or for another machine: its address, its port as a little-endian
/// `u16`, and the contents.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Datagram<'a> {
    pub address: Ipv4Addr,
    pub port: u16,
    pub data: &'a [u8],
}

/// What is left of a frame after the Ethernet, IPv4 and UDP headers.
pub const MAX_DATA: usize = MAX_FRAME - 14 - 20 - 8;
pub const MAX_DATAGRAM: usize = 6 + MAX_DATA;

impl<'a> Datagram<'a> {
    /// `None` if there is too much data.
    pub fn encode<'b>(&self, buffer: &'b mut [u8; MAX_DATAGRAM]) -> Option<&'b [u8]> {
        let message = buffer.get_mut(..6 + self.data.len())?;
        message[..4].copy_from_slice(&self.address.octets());
        message[4..6].copy_from_slice(&self.port.to_le_bytes());
        message[6..].copy_from_slice(self.data);
        Some(message)
    }

    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let ([a, b, c, d, low, high], data) = message.split_first_chunk()?;
        (data.len() <= MAX_DATA).then_some(Self {
            address: Ipv4Addr::new(*a, *b, *c, *d),
            port: u16::from_le_bytes([*low, *high]),
            data,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NetworkError {
    /// The network has not assigned an address yet.
    NotConnected = 1,
    /// The machine did not reply in time.
    NoReply = 2,
    PortInUse = 3,
    /// Too many ports are open.
    TooMany = 4,
    BadRequest = 5,
    /// There is no path to that address.
    Unreachable = 6,
    /// The service is gone, which it also is without a network card, or it broke
    /// the rules above.
    NoAnswer = 7,
}

impl NetworkError {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::NotConnected,
            2 => Self::NoReply,
            3 => Self::PortInUse,
            4 => Self::TooMany,
            5 => Self::BadRequest,
            6 => Self::Unreachable,
            _ => Self::NoAnswer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ADDRESS: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);

    #[test]
    fn requests_round_trip_and_bad_ones_are_refused() {
        for request in [
            NetworkRequest::Status,
            NetworkRequest::Ping { address: ADDRESS },
            NetworkRequest::Open { port: 0x1234 },
        ] {
            let mut buffer = [0; MAX_REQUEST];
            let message = request.encode(&mut buffer);
            assert_eq!(NetworkRequest::decode(message), Some(request));
            let mut longer = message.to_vec();
            longer.push(0);
            assert_eq!(NetworkRequest::decode(&longer), None);
            assert_eq!(NetworkRequest::decode(&message[..message.len() - 1]), None);
        }
        assert_eq!(NetworkRequest::decode(&[9]), None);
    }

    #[test]
    fn status_round_trips() {
        let mut status = Status {
            hardware: [1, 2, 3, 4, 5, 6],
            address: Some(ADDRESS),
            prefix: 24,
            gateway: Some(Ipv4Addr::new(10, 0, 2, 2)),
        };
        assert_eq!(Status::decode(&status.encode()), Some(status));
        (status.address, status.gateway) = (None, None);
        assert_eq!(Status::decode(&status.encode()), Some(status));
        assert_eq!(Status::decode(&[0; Status::SIZE + 1]), None);
    }

    #[test]
    fn datagrams_round_trip_up_to_the_limit() {
        let mut buffer = [0; MAX_DATAGRAM];
        for length in [0, 1, MAX_DATA] {
            let datagram = Datagram {
                address: ADDRESS,
                port: 53,
                data: &vec![7; length],
            };
            let message = datagram.encode(&mut buffer).unwrap();
            assert_eq!(Datagram::decode(message), Some(datagram));
        }
        let data = &[0; MAX_DATA + 1];
        let (address, port) = (ADDRESS, 1);
        assert_eq!(
            Datagram {
                address,
                port,
                data
            }
            .encode(&mut buffer),
            None
        );
        assert_eq!(Datagram::decode(&[0; MAX_DATAGRAM + 1]), None);
        assert_eq!(Datagram::decode(&[0; 5]), None);
    }

    #[test]
    fn error_codes_round_trip() {
        for code in 1..=7 {
            assert_eq!(NetworkError::from_code(code) as u8, code);
        }
    }
}
