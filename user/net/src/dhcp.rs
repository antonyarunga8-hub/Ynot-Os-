//! Getting an address from the network. Follows RFC 2131, except that renewing
//! a lease asks every server at once, which is simpler and also allowed later
//! in a lease.

use crate::packet::{Buffer, Hardware};
use core::net::Ipv4Addr;

pub const CLIENT_PORT: u16 = 68;
pub const SERVER_PORT: u16 = 67;

const MARK: [u8; 4] = [99, 130, 83, 99];
/// The part of every message before the options.
const FIXED: usize = 236;

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACCEPTED: u8 = 5;
const REFUSED: u8 = 6;

const SECOND: u64 = 1000;
/// Shorter leases are refused, because renewing them would keep us busy.
const SHORTEST_LEASE: u32 = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Config {
    pub address: Ipv4Addr,
    pub prefix: u8,
    pub gateway: Option<Ipv4Addr>,
}

impl Config {
    pub fn is_local(&self, other: Ipv4Addr) -> bool {
        let shared = !0u32 << (32 - self.prefix);
        self.address.to_bits() & shared == other.to_bits() & shared
    }

    /// The first and the last address of our network belong to no machine.
    fn is_edge(&self, address: Ipv4Addr) -> bool {
        let own = !(!0u32 << (32 - self.prefix));
        let rest = address.to_bits() & own;
        self.is_local(address) && (rest == 0 || rest == own)
    }

    /// Whether a packet to this address is for one machine that is not us.
    pub fn is_other_machine(&self, address: Ipv4Addr) -> bool {
        is_machine(address) && address != self.address && !self.is_edge(address)
    }
}

/// Whether an address can belong to a single machine on a network.
pub fn is_machine(address: Ipv4Addr) -> bool {
    !(address.is_unspecified()
        || address.is_loopback()
        || address.is_multicast()
        || address.is_broadcast())
}

#[derive(Clone, Copy, Debug)]
struct Reply {
    kind: u8,
    config: Config,
    server: Ipv4Addr,
    seconds: u32,
}

impl Reply {
    fn parse(message: &[u8], transaction: u32, hardware: Hardware) -> Option<Self> {
        let (fixed, options) = message.split_at_checked(FIXED)?;
        let mut options = options.strip_prefix(&MARK)?;
        let is_ours = fixed[..3] == [2, 1, 6]
            && fixed[4..8] == transaction.to_be_bytes()
            && fixed[28..34] == hardware;
        if !is_ours {
            return None;
        }
        let (mut kind, mut mask, mut gateway, mut server, mut seconds) =
            (None, None, None, None, 0);
        while let [option, rest @ ..] = options {
            match option {
                0 => options = rest,
                255 => break,
                _ => {
                    let (length, rest) = rest.split_first()?;
                    let (value, rest) = rest.split_at_checked(*length as usize)?;
                    let number = value.first_chunk().map(|v| u32::from_be_bytes(*v));
                    match option {
                        1 => mask = number,
                        3 => gateway = number.map(Ipv4Addr::from_bits),
                        51 => seconds = number?,
                        53 => kind = value.first().copied(),
                        54 => server = number.map(Ipv4Addr::from_bits),
                        _ => {}
                    }
                    options = rest;
                }
            }
        }
        let mask = mask.unwrap_or(0);
        let config = Config {
            address: Ipv4Addr::new(fixed[16], fixed[17], fixed[18], fixed[19]),
            prefix: mask.leading_ones() as u8,
            gateway: None,
        };
        let (kind, server) = (kind?, server?);
        if kind != REFUSED {
            let is_usable = (8..=30).contains(&config.prefix)
                && mask.count_ones() == mask.leading_ones()
                && is_machine(config.address)
                && !config.is_edge(config.address)
                && seconds >= SHORTEST_LEASE;
            if !is_usable {
                return None;
            }
        }
        // Without a usable gateway, the local network still works.
        let is_reachable = |g: &Ipv4Addr| config.is_local(*g) && config.is_other_machine(*g);
        Some(Self {
            kind,
            config: Config {
                gateway: gateway.filter(|g| kind != REFUSED && is_reachable(g)),
                ..config
            },
            server,
            seconds,
        })
    }
}

#[derive(Clone, Copy, Debug)]
enum State {
    /// Looking for a server.
    Searching { tries: u32 },
    /// Accepting a server's offer.
    Asking { offer: Reply, tries: u32 },
    Holding {
        config: Config,
        server: Ipv4Addr,
        ends: u64,
    },
}

/// What to do after something happened.
#[derive(Debug, Default)]
pub struct Outcome {
    /// To be sent to every machine, from the current address if there is one.
    pub message: Option<Buffer>,
    /// The address was assigned, changed or lost.
    pub changed: bool,
}

pub struct Client {
    hardware: Hardware,
    /// Tells our conversations from others'. Can be guessed.
    transaction: u32,
    state: State,
    /// When to act next.
    next: u64,
}

impl Client {
    pub fn new(hardware: Hardware, now: u64) -> Self {
        let [.., a, b, c, d] = hardware;
        Self {
            hardware,
            transaction: u32::from_be_bytes([a, b, c, d]) ^ now as u32,
            state: State::Searching { tries: 0 },
            next: now,
        }
    }

    pub fn config(&self) -> Option<Config> {
        match self.state {
            State::Holding { config, .. } => Some(config),
            _ => None,
        }
    }

    /// When [`Self::tick`] has something to do.
    pub fn next(&self) -> u64 {
        self.next
    }

    fn message(&self, kind: u8, current: Ipv4Addr, wanted: Option<(Ipv4Addr, Ipv4Addr)>) -> Buffer {
        let mut fixed = [0; FIXED];
        fixed[..3].copy_from_slice(&[1, 1, 6]);
        fixed[4..8].copy_from_slice(&self.transaction.to_be_bytes());
        // Answers must go to everyone while we have no address.
        fixed[10] = if current.is_unspecified() { 0x80 } else { 0 };
        fixed[12..16].copy_from_slice(&current.octets());
        fixed[28..34].copy_from_slice(&self.hardware);
        let mut wish = [0; 12];
        if let Some((address, server)) = wanted {
            wish[..2].copy_from_slice(&[50, 4]);
            wish[2..6].copy_from_slice(&address.octets());
            wish[6..8].copy_from_slice(&[54, 4]);
            wish[8..].copy_from_slice(&server.octets());
        }
        // The largest message we accept, the mask and gateway we want to know,
        // and the end. Then up to the 300 bytes that old servers insist on.
        let ending = [
            57,
            2,
            576u16.to_be_bytes()[0],
            576u16.to_be_bytes()[1],
            55,
            2,
            1,
            3,
            255,
        ];
        Buffer::new(&[&fixed, &MARK, &[53, 1, kind], &wish, &ending, &[0; 36]])
    }

    fn request(&self, offer: Reply) -> Buffer {
        let wanted = Some((offer.config.address, offer.server));
        self.message(REQUEST, Ipv4Addr::UNSPECIFIED, wanted)
    }

    fn restart(&mut self, at: u64) {
        self.state = State::Searching { tries: 0 };
        self.next = at;
    }

    pub fn tick(&mut self, now: u64) -> Outcome {
        let mut outcome = Outcome::default();
        if now < self.next {
            return outcome;
        }
        if let State::Holding { ends, .. } = self.state
            && now >= ends
        {
            self.restart(now);
            outcome.changed = true;
        }
        if let State::Asking { tries: 4.., .. } = self.state {
            self.restart(now);
        }
        match &mut self.state {
            State::Searching { tries } => {
                // Twice as long each time, up to about a minute.
                self.next = now + ((2 * SECOND) << (*tries).min(5));
                *tries += 1;
                self.transaction = self.transaction.wrapping_mul(0x9E37_79B1) ^ now as u32;
                outcome.message = Some(self.message(DISCOVER, Ipv4Addr::UNSPECIFIED, None));
            }
            State::Asking { offer, tries } => {
                *tries += 1;
                self.next = now + 2 * SECOND;
                let offer = *offer;
                outcome.message = Some(self.request(offer));
            }
            State::Holding { config, ends, .. } => {
                // Halfway through what is left, but not more than once a minute.
                self.next = (now + ((*ends - now) / 2).max(60 * SECOND)).min(*ends);
                let address = config.address;
                outcome.message = Some(self.message(REQUEST, address, None));
            }
        }
        outcome
    }

    pub fn receive(&mut self, now: u64, message: &[u8]) -> Outcome {
        let mut outcome = Outcome::default();
        let Some(reply) = Reply::parse(message, self.transaction, self.hardware) else {
            return outcome;
        };
        let expected = match self.state {
            State::Searching { .. } => None,
            State::Asking { offer, .. } => Some((offer.server, offer.config.address)),
            State::Holding { server, config, .. } => Some((server, config.address)),
        };
        match (reply.kind, expected) {
            (OFFER, None) => {
                self.state = State::Asking {
                    offer: reply,
                    tries: 1,
                };
                self.next = now + 2 * SECOND;
                outcome.message = Some(self.request(reply));
            }
            (ACCEPTED, Some((server, address)))
                if reply.server == server && reply.config.address == address =>
            {
                let length = reply.seconds as u64 * SECOND;
                outcome.changed = self.config() != Some(reply.config);
                self.state = State::Holding {
                    config: reply.config,
                    server,
                    ends: now + length,
                };
                self.next = now + length / 2;
            }
            (REFUSED, Some((server, _))) if reply.server == server => {
                outcome.changed = self.config().is_some();
                self.restart(now + SECOND);
            }
            _ => {}
        }
        outcome
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const SERVER: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 2);
    pub const GIVEN: Ipv4Addr = Ipv4Addr::new(10, 0, 2, 15);
    const US: Hardware = [2, 0, 0, 0, 0, 1];

    /// Answers a client's message as a server would.
    pub fn answer(message: &[u8], kind: u8, address: Ipv4Addr, options: &[u8]) -> Vec<u8> {
        let mut reply = message[..FIXED].to_vec();
        reply[0] = 2;
        reply[16..20].copy_from_slice(&address.octets());
        reply.extend(MARK);
        reply.extend([53, 1, kind, 54, 4]);
        reply.extend(SERVER.octets());
        reply.extend(options);
        reply.push(255);
        reply
    }

    pub const GOOD: &[u8] = &[
        1, 4, 255, 255, 255, 0, 0, 3, 4, 10, 0, 2, 2, 51, 4, 0, 0, 14, 16, 12, 1, b'x',
    ];

    fn kind_of(message: &Buffer) -> u8 {
        message.as_bytes()[FIXED + 6]
    }

    fn connected() -> (Client, Vec<u8>) {
        let mut client = Client::new(US, 0);
        let discover = client.tick(0).message.unwrap();
        assert_eq!(kind_of(&discover), DISCOVER);
        assert!(discover.as_bytes().len() >= 300);
        let offer = answer(discover.as_bytes(), OFFER, GIVEN, GOOD);
        let request = client.receive(10, &offer).message.unwrap();
        assert_eq!(kind_of(&request), REQUEST);
        assert_eq!(client.config(), None);
        let accepted = answer(request.as_bytes(), ACCEPTED, GIVEN, GOOD);
        assert!(client.receive(20, &accepted).changed);
        (client, accepted)
    }

    #[test]
    fn gets_renews_and_loses_an_address() {
        let (mut client, accepted) = connected();
        let config = Config {
            address: GIVEN,
            prefix: 24,
            gateway: Some(SERVER),
        };
        assert_eq!(client.config(), Some(config));
        // An hour, so the first renewal is after half of it.
        assert_eq!(client.next(), 20 + 1800 * SECOND);
        assert!(client.tick(1000 * SECOND).message.is_none());
        let renewal = client.tick(client.next()).message.unwrap();
        assert_eq!(kind_of(&renewal), REQUEST);
        assert_eq!(renewal.as_bytes()[12..16], GIVEN.octets());
        let outcome = client.receive(1900 * SECOND, &accepted);
        assert!(!outcome.changed);
        assert_eq!(client.next(), 3700 * SECOND);
        // Nobody answers any more.
        let mut asked = 0;
        while client.config().is_some() {
            asked += 1;
            assert!(asked < 40);
            client.tick(client.next());
        }
        assert!(asked > 3 && client.next() >= 5500 * SECOND);
    }

    #[test]
    fn a_refusal_starts_again() {
        let (mut client, accepted) = connected();
        let refusal = answer(&accepted, REFUSED, Ipv4Addr::UNSPECIFIED, &[]);
        assert!(client.receive(50, &refusal).changed);
        assert_eq!(client.config(), None);
        let message = client.tick(client.next()).message.unwrap();
        assert_eq!(kind_of(&message), DISCOVER);
    }

    #[test]
    fn silence_makes_it_ask_less_and_less() {
        let mut client = Client::new(US, 0);
        let mut times = Vec::new();
        for _ in 0..8 {
            let now = client.next();
            times.push(now / SECOND);
            assert!(client.tick(now).message.is_some());
        }
        assert_eq!(times, [0, 2, 6, 14, 30, 62, 126, 190]);
        // A server that offers and then falls silent is given up on.
        let discover = client.tick(client.next()).message.unwrap();
        client.receive(
            client.next() - 1,
            &answer(discover.as_bytes(), OFFER, GIVEN, GOOD),
        );
        let kinds: Vec<_> = (0..4)
            .map(|_| kind_of(&client.tick(client.next()).message.unwrap()))
            .collect();
        assert_eq!(kinds, [REQUEST, REQUEST, REQUEST, DISCOVER]);
    }

    #[test]
    fn useless_offers_are_ignored() {
        let mut client = Client::new(US, 0);
        let discover = client.tick(0).message.unwrap();
        let mask = |bytes: [u8; 4]| {
            let mut options = GOOD.to_vec();
            options[2..6].copy_from_slice(&bytes);
            options
        };
        let other = Ipv4Addr::new;
        for (address, options) in [
            (other(0, 0, 0, 0), GOOD.to_vec()),
            (other(127, 0, 0, 1), GOOD.to_vec()),
            (other(224, 0, 0, 1), GOOD.to_vec()),
            (other(10, 0, 2, 0), GOOD.to_vec()),
            (other(10, 0, 2, 255), GOOD.to_vec()),
            (GIVEN, mask([255, 0, 255, 0])),
            (GIVEN, mask([0; 4])),
            (GIVEN, mask([255; 4])),
            // No lease time, one that is too short, and options that are cut off.
            (GIVEN, GOOD[..6].to_vec()),
            (GIVEN, [&GOOD[..6], &[51, 4, 0, 0, 0, 59]].concat()),
            (GIVEN, [GOOD, &[1, 200]].concat()),
        ] {
            let offer = answer(discover.as_bytes(), OFFER, address, &options);
            let outcome = client.receive(1, &offer);
            assert!(outcome.message.is_none(), "{address} {options:?}");
        }
        let good = answer(discover.as_bytes(), OFFER, GIVEN, GOOD);
        // For someone else.
        for at in [4, 28] {
            let mut offer = good.clone();
            offer[at] ^= 1;
            assert!(client.receive(1, &offer).message.is_none());
        }
        // An unusable gateway does not matter.
        let mut options = GOOD.to_vec();
        options[9] = 99;
        let offer = answer(discover.as_bytes(), OFFER, GIVEN, &options);
        assert!(client.receive(1, &offer).message.is_some());
        let accepted = answer(discover.as_bytes(), ACCEPTED, GIVEN, &options);
        assert!(client.receive(2, &accepted).changed);
        assert_eq!(client.config().unwrap().gateway, None);
    }
}
