//! The network protocols, apart from the card, the clock and the clients.
//! `user/programs/src/bin/network.rs` does the rest.
//!
//! All times are in milliseconds since some moment in the past.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod dhcp;
mod packet;

use core::net::Ipv4Addr;
pub use dhcp::Config;
use dhcp::{CLIENT_PORT, Client, SERVER_PORT};
use packet::{
    Arp, Buffer, EVERYONE, Echo, Frame, Hardware, MAX_PACKET, PROTOCOL_ICMP, PROTOCOL_UDP, Packet,
    TYPE_ARP, TYPE_IP, Udp,
};
use ynot_abi::network::MAX_DATA;

/// Machines on the local network whose hardware address is known or wanted.
const NEIGHBOURS: usize = 8;
/// After this long, a neighbour is asked for its address again.
const FRESH: u64 = 60_000;
const ASK_AGAIN: u64 = 1000;
const MAX_ASKED: u32 = 3;
/// Packets that wait until a neighbour's hardware address is known.
const HELD: usize = 8;

/// Marks our echo requests.
const ECHO_IDENTIFIER: u16 = 0x594E;

/// Sends a frame.
pub type Wire<'a> = &'a mut dyn FnMut(&[u8]);

/// There is no path to that address, or we have none ourselves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SendError {
    NotConnected,
    Unreachable,
    TooLong,
}

/// Something in a frame that a client may be waiting for.
#[derive(Debug, PartialEq, Eq)]
pub enum Event<'a> {
    Nothing,
    /// Our own address was assigned, changed or lost.
    AddressChanged,
    EchoAnswer {
        from: Ipv4Addr,
        sequence: u16,
    },
    Datagram {
        from: Ipv4Addr,
        from_port: u16,
        to_port: u16,
        data: &'a [u8],
    },
}

struct Neighbour {
    address: Ipv4Addr,
    hardware: Option<Hardware>,
    /// When it answered or was last asked.
    since: u64,
    asked: u32,
}

pub struct Stack {
    hardware: Hardware,
    client: Client,
    neighbours: [Option<Neighbour>; NEIGHBOURS],
    /// Each with the address of the neighbour it must go to.
    held: [Option<(Ipv4Addr, Buffer)>; HELD],
    identification: u16,
}

impl Stack {
    pub fn new(hardware: Hardware, now: u64) -> Self {
        Self {
            hardware,
            client: Client::new(hardware, now),
            neighbours: [const { None }; NEIGHBOURS],
            held: [None; HELD],
            identification: 0,
        }
    }

    pub fn hardware(&self) -> Hardware {
        self.hardware
    }

    pub fn config(&self) -> Option<Config> {
        self.client.config()
    }

    /// When [`Self::tick`] has something to do.
    pub fn next(&self) -> u64 {
        let waiting = self.neighbours.iter().flatten();
        let times = waiting
            .filter(|n| n.hardware.is_none())
            .map(|n| n.since + ASK_AGAIN);
        times.fold(self.client.next(), u64::min)
    }

    /// Does what is due. Returns whether our own address changed.
    pub fn tick(&mut self, now: u64, wire: Wire) -> bool {
        for index in 0..NEIGHBOURS {
            let Some(neighbour) = &mut self.neighbours[index] else {
                continue;
            };
            if neighbour.hardware.is_some() || now < neighbour.since + ASK_AGAIN {
                continue;
            }
            if neighbour.asked < MAX_ASKED {
                neighbour.asked += 1;
                neighbour.since = now;
                let address = neighbour.address;
                self.ask(address, wire);
            } else {
                let address = neighbour.address;
                self.neighbours[index] = None;
                self.discard_held(address);
            }
        }
        let outcome = self.client.tick(now);
        self.follow(outcome, wire)
    }

    pub fn receive<'a>(&mut self, now: u64, bytes: &'a [u8], wire: Wire) -> Event<'a> {
        let Some(frame) = Frame::parse(bytes) else {
            return Event::Nothing;
        };
        if frame.to != self.hardware && frame.to != EVERYONE {
            return Event::Nothing;
        }
        match frame.kind {
            TYPE_ARP => {
                if let Some(arp) = Arp::parse(frame.payload) {
                    self.receive_arp(now, &arp, frame.from, wire);
                }
                Event::Nothing
            }
            TYPE_IP => match Packet::parse(frame.payload) {
                Some(packet) => self.receive_packet(now, &packet, wire),
                None => Event::Nothing,
            },
            _ => Event::Nothing,
        }
    }

    /// Asks whether a machine is there. [`Event::EchoAnswer`] is the answer.
    pub fn ping(
        &mut self,
        now: u64,
        to: Ipv4Addr,
        sequence: u16,
        wire: Wire,
    ) -> Result<(), SendError> {
        let [a, b] = ECHO_IDENTIFIER.to_be_bytes();
        let [c, d] = sequence.to_be_bytes();
        let mut contents = [b'Y'; 36];
        contents[..4].copy_from_slice(&[a, b, c, d]);
        let echo = Echo {
            is_answer: false,
            contents: &contents,
        };
        self.send(now, to, PROTOCOL_ICMP, echo.build().as_bytes(), wire)
    }

    pub fn send_datagram(
        &mut self,
        now: u64,
        from_port: u16,
        to: (Ipv4Addr, u16),
        data: &[u8],
        wire: Wire,
    ) -> Result<(), SendError> {
        if data.len() > MAX_DATA {
            return Err(SendError::TooLong);
        }
        let own = self.config().ok_or(SendError::NotConnected)?.address;
        let udp = Udp {
            from: from_port,
            to: to.1,
            data,
        };
        let payload = udp.build(own, to.0);
        self.send(now, to.0, PROTOCOL_UDP, payload.as_bytes(), wire)
    }

    fn transmit(&self, to: Hardware, kind: u16, payload: &[u8], wire: Wire) {
        let from = self.hardware;
        let frame = Frame {
            to,
            from,
            kind,
            payload,
        };
        wire(frame.build().as_bytes());
    }

    /// Sends a DHCP message if there is one.
    fn follow(&mut self, outcome: dhcp::Outcome, wire: Wire) -> bool {
        if outcome.changed {
            // They belong to the network that we had an address in.
            self.neighbours = [const { None }; NEIGHBOURS];
            self.held = [None; HELD];
        }
        if let Some(message) = outcome.message {
            let from = self.config().map_or(Ipv4Addr::UNSPECIFIED, |c| c.address);
            let to = Ipv4Addr::BROADCAST;
            let udp = Udp {
                from: CLIENT_PORT,
                to: SERVER_PORT,
                data: message.as_bytes(),
            };
            let packet = Packet {
                from,
                to,
                protocol: PROTOCOL_UDP,
                payload: udp.build(from, to).as_bytes(),
            }
            .build(self.next_identification());
            self.transmit(EVERYONE, TYPE_IP, packet.as_bytes(), wire);
        }
        outcome.changed
    }

    fn next_identification(&mut self) -> u16 {
        self.identification = self.identification.wrapping_add(1);
        self.identification
    }

    /// Asks everyone who has an address.
    fn ask(&self, address: Ipv4Addr, wire: Wire) {
        if let Some(config) = self.config() {
            let arp = Arp {
                is_answer: false,
                from: (self.hardware, config.address),
                to: ([0; 6], address),
            };
            self.transmit(EVERYONE, TYPE_ARP, arp.build().as_bytes(), wire);
        }
    }

    fn send(
        &mut self,
        now: u64,
        to: Ipv4Addr,
        protocol: u8,
        payload: &[u8],
        wire: Wire,
    ) -> Result<(), SendError> {
        let config = self.config().ok_or(SendError::NotConnected)?;
        if !config.is_other_machine(to) {
            return Err(SendError::Unreachable);
        }
        let next = match config.is_local(to) {
            true => to,
            false => config.gateway.ok_or(SendError::Unreachable)?,
        };
        if payload.len() > MAX_PACKET - packet::IP {
            return Err(SendError::TooLong);
        }
        let packet = Packet {
            from: config.address,
            to,
            protocol,
            payload,
        }
        .build(self.next_identification());

        let known = self.neighbours.iter().flatten().find(|n| n.address == next);
        if let Some(neighbour) = known
            && let Some(hardware) = neighbour.hardware
            && now < neighbour.since + FRESH
        {
            self.transmit(hardware, TYPE_IP, packet.as_bytes(), wire);
            return Ok(());
        }
        let place = self.place_for(next);
        let previous = self.neighbours[place].as_ref();
        let previous = previous.map(|n| (n.address, n.hardware.is_none()));
        if let Some((other, _)) = previous.filter(|(address, _)| *address != next) {
            self.discard_held(other);
        }
        // If too many are waiting, this one is lost, as on any network.
        if let Some(free) = self.held.iter_mut().find(|held| held.is_none()) {
            *free = Some((next, packet));
        }
        // Otherwise it has been asked already.
        if previous != Some((next, true)) {
            self.neighbours[place] = Some(Neighbour {
                address: next,
                hardware: None,
                since: now,
                asked: 1,
            });
            self.ask(next, wire);
        }
        Ok(())
    }

    fn discard_held(&mut self, address: Ipv4Addr) {
        for held in &mut self.held {
            held.take_if(|(next, _)| *next == address);
        }
    }

    /// Where a neighbour is or can be: its own place, a free one, or the oldest.
    fn place_for(&self, address: Ipv4Addr) -> usize {
        let rank = |neighbour: &Option<Neighbour>| match neighbour {
            Some(n) if n.address == address => (0, 0),
            None => (1, 0),
            Some(n) => (2, n.since),
        };
        let places = self.neighbours.iter().enumerate();
        places
            .min_by_key(|(_, n)| rank(n))
            .map_or(0, |(index, _)| index)
    }

    fn receive_arp(&mut self, now: u64, arp: &Arp, from: Hardware, wire: Wire) {
        let Some(config) = self.config() else {
            return;
        };
        // An odd first byte means a group of machines.
        let is_plausible = arp.from.0 == from && from[0] & 1 == 0 && from != self.hardware;
        if arp.to.1 != config.address || !is_plausible {
            return;
        }
        if !arp.is_answer {
            let answer = Arp {
                is_answer: true,
                from: (self.hardware, config.address),
                to: arp.from,
            };
            self.transmit(from, TYPE_ARP, answer.build().as_bytes(), wire);
            return;
        }
        // Only what we asked for, so that nobody can replace a known neighbour.
        let mut neighbours = self.neighbours.iter_mut().flatten();
        let asked = neighbours.find(|n| n.address == arp.from.1 && n.hardware.is_none());
        if let Some(neighbour) = asked {
            neighbour.hardware = Some(from);
            neighbour.since = now;
            for index in 0..HELD {
                let is_for_it = |held: &mut (Ipv4Addr, Buffer)| held.0 == arp.from.1;
                if let Some((_, packet)) = self.held[index].take_if(is_for_it) {
                    self.transmit(from, TYPE_IP, packet.as_bytes(), wire);
                }
            }
        }
    }

    fn receive_packet<'a>(&mut self, now: u64, packet: &Packet<'a>, wire: Wire) -> Event<'a> {
        let udp = match packet.protocol {
            PROTOCOL_UDP => Udp::parse(packet),
            _ => None,
        };
        // These come before we have an address, so they can be sent to any.
        if let Some(udp) = &udp
            && (udp.from, udp.to) == (SERVER_PORT, CLIENT_PORT)
        {
            let outcome = self.client.receive(now, udp.data);
            return match self.follow(outcome, wire) {
                true => Event::AddressChanged,
                false => Event::Nothing,
            };
        }
        let Some(config) = self.config() else {
            return Event::Nothing;
        };
        // Nothing that was sent to a group is answered or passed on.
        if packet.to != config.address || !config.is_other_machine(packet.from) {
            return Event::Nothing;
        }
        if let Some(udp) = udp {
            return Event::Datagram {
                from: packet.from,
                from_port: udp.from,
                to_port: udp.to,
                data: udp.data,
            };
        }
        if packet.protocol != PROTOCOL_ICMP {
            return Event::Nothing;
        }
        match Echo::parse(packet.payload) {
            Some(echo) if !echo.is_answer => {
                let answer = Echo {
                    is_answer: true,
                    ..echo
                };
                // Failing means that there is no way back.
                let _ = self.send(
                    now,
                    packet.from,
                    PROTOCOL_ICMP,
                    answer.build().as_bytes(),
                    wire,
                );
                Event::Nothing
            }
            Some(echo) if packet::word(echo.contents, 0) == ECHO_IDENTIFIER => Event::EchoAnswer {
                from: packet.from,
                sequence: packet::word(echo.contents, 2),
            },
            _ => Event::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::dhcp::tests::{GIVEN, GOOD, SERVER, answer};
    use super::*;

    const US: Hardware = [2, 0, 0, 0, 0, 1];
    const THEM: Hardware = [2, 0, 0, 0, 0, 2];
    const FAR: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 7);

    /// Runs `action` and returns the frames it sent.
    fn sent<T>(action: impl FnOnce(Wire) -> T) -> (T, Vec<Vec<u8>>) {
        let mut frames = Vec::new();
        let result = action(&mut |frame| frames.push(frame.to_vec()));
        (result, frames)
    }

    fn frame(kind: u16, payload: &[u8]) -> Vec<u8> {
        let (to, from) = (US, THEM);
        Frame {
            to,
            from,
            kind,
            payload,
        }
        .build()
        .as_bytes()
        .to_vec()
    }

    fn packet(from: Ipv4Addr, to: Ipv4Addr, protocol: u8, payload: &[u8]) -> Vec<u8> {
        let packet = Packet {
            from,
            to,
            protocol,
            payload,
        };
        frame(TYPE_IP, packet.build(1).as_bytes())
    }

    fn udp(from: Ipv4Addr, to: Ipv4Addr, ports: (u16, u16), data: &[u8]) -> Vec<u8> {
        let udp = Udp {
            from: ports.0,
            to: ports.1,
            data,
        };
        packet(from, to, PROTOCOL_UDP, udp.build(from, to).as_bytes())
    }

    fn arp(is_answer: bool, sender: Ipv4Addr, target: Ipv4Addr) -> Vec<u8> {
        let (from, to) = ((THEM, sender), (US, target));
        frame(
            TYPE_ARP,
            Arp {
                is_answer,
                from,
                to,
            }
            .build()
            .as_bytes(),
        )
    }

    /// The payload of a DHCP message in a frame.
    fn dhcp_part(frame: &[u8]) -> &[u8] {
        let packet = Packet::parse(Frame::parse(frame).unwrap().payload).unwrap();
        assert_eq!(packet.to, Ipv4Addr::BROADCAST);
        Udp::parse(&packet).unwrap().data
    }

    fn connected() -> Stack {
        let mut stack = Stack::new(US, 0);
        let (_, frames) = sent(|w| stack.tick(0, w));
        let reply = |data: &[u8]| udp(SERVER, Ipv4Addr::BROADCAST, (67, 68), data);
        let offer = reply(&answer(dhcp_part(&frames[0]), 2, GIVEN, GOOD));
        let (_, frames) = sent(|w| stack.receive(1, &offer, w) == Event::Nothing);
        let accepted = reply(&answer(dhcp_part(&frames[0]), 5, GIVEN, GOOD));
        let (event, _) = sent(|w| stack.receive(2, &accepted, w) == Event::AddressChanged);
        assert!(event);
        assert_eq!(stack.config().unwrap().address, GIVEN);
        stack
    }

    #[test]
    fn finds_a_neighbour_then_sends() {
        let mut stack = connected();
        let (result, frames) = sent(|w| stack.send_datagram(10, 7, (SERVER, 9), b"one", w));
        assert_eq!((result, frames.len()), (Ok(()), 1));
        let question = Frame::parse(&frames[0]).unwrap();
        assert_eq!((question.to, question.kind), (EVERYONE, TYPE_ARP));
        assert_eq!(Arp::parse(question.payload).unwrap().to.1, SERVER);
        // It is asked again, and both packets wait.
        assert_eq!(stack.next(), 1010);
        let (_, frames) = sent(|w| stack.send_datagram(20, 7, (SERVER, 9), b"two", w));
        assert!(frames.is_empty());
        assert_eq!(sent(|w| stack.tick(1010, w)).1.len(), 1);
        let (_, frames) =
            sent(|w| stack.receive(1100, &arp(true, SERVER, GIVEN), w) == Event::Nothing);
        assert_eq!(frames.len(), 2);
        for (frame, data) in frames.iter().zip([b"one", b"two"]) {
            let packet = Packet::parse(Frame::parse(frame).unwrap().payload).unwrap();
            let udp = Udp::parse(&packet).unwrap();
            assert_eq!(
                (packet.from, udp.from, udp.to, udp.data),
                (GIVEN, 7, 9, &data[..])
            );
        }
        // Now it is known, for a while.
        let (_, frames) = sent(|w| stack.send_datagram(1200, 7, (SERVER, 9), b"", w));
        assert_eq!(Frame::parse(&frames[0]).unwrap().to, THEM);
        let (_, frames) = sent(|w| stack.send_datagram(1100 + FRESH, 7, (SERVER, 9), b"", w));
        assert_eq!(Frame::parse(&frames[0]).unwrap().kind, TYPE_ARP);
    }

    #[test]
    fn gives_up_on_a_silent_neighbour() {
        let mut stack = connected();
        let (_, frames) = sent(|w| {
            stack.ping(0, Ipv4Addr::new(10, 0, 2, 99), 1, w).unwrap();
            for now in (0..10_000).step_by(100) {
                stack.tick(now, w);
            }
        });
        assert_eq!(frames.len(), MAX_ASKED as usize);
        assert!(stack.held.iter().all(Option::is_none));
        assert!(stack.next() > 10_000);
    }

    #[test]
    fn packets_wait_for_more_neighbours_than_fit() {
        let mut stack = connected();
        let machine = |index: usize| Ipv4Addr::new(10, 0, 2, 100 + index as u8);
        let count = NEIGHBOURS + 3;
        let _ = sent(|w| {
            for index in 0..count {
                stack.ping(index as u64, machine(index), 1, w).unwrap();
            }
        });
        let mut arrived = 0;
        for index in 0..count {
            let answer = arp(true, machine(index), GIVEN);
            let (_, frames) = sent(|w| stack.receive(50, &answer, w) == Event::Nothing);
            arrived += frames.len();
        }
        // The first ones had to make room, and nothing is left behind.
        assert_eq!(arrived, HELD);
        assert!(stack.held.iter().all(Option::is_none));
    }

    #[test]
    fn other_networks_are_reached_through_the_gateway() {
        let mut stack = connected();
        let (_, frames) = sent(|w| stack.ping(10, FAR, 5, w));
        let question = Arp::parse(Frame::parse(&frames[0]).unwrap().payload).unwrap();
        assert_eq!(question.to.1, SERVER);
        let (_, frames) =
            sent(|w| stack.receive(20, &arp(true, SERVER, GIVEN), w) == Event::Nothing);
        let request = Packet::parse(Frame::parse(&frames[0]).unwrap().payload).unwrap();
        assert_eq!(request.to, FAR);
        let contents = Echo::parse(request.payload).unwrap().contents;
        let reply = Echo {
            is_answer: true,
            contents,
        }
        .build();
        let reply = packet(FAR, GIVEN, PROTOCOL_ICMP, reply.as_bytes());
        let (event, _) = sent(|w| format!("{:?}", stack.receive(30, &reply, w)));
        assert_eq!(
            event,
            format!(
                "{:?}",
                Event::EchoAnswer {
                    from: FAR,
                    sequence: 5
                }
            )
        );
    }

    #[test]
    fn some_addresses_are_never_sent_to() {
        let mut stack = connected();
        for to in [
            [0, 0, 0, 0],
            [127, 0, 0, 1],
            [224, 0, 0, 1],
            [255; 4],
            [10, 0, 2, 0],
            [10, 0, 2, 255],
            [10, 0, 2, 15],
        ] {
            let (result, frames) = sent(|w| stack.ping(0, to.into(), 1, w));
            assert_eq!(
                (result, frames.len()),
                (Err(SendError::Unreachable), 0),
                "{to:?}"
            );
        }
        // These only look like the edges of our own network.
        assert_eq!(
            sent(|w| stack.ping(0, [10, 0, 3, 255].into(), 1, w)).0,
            Ok(())
        );
        let long = [0; MAX_DATA + 1];
        let mut send = |data: &[u8]| sent(|w| stack.send_datagram(0, 1, (SERVER, 1), data, w)).0;
        assert_eq!(send(&long), Err(SendError::TooLong));
        assert_eq!(send(&long[1..]), Ok(()));
        let mut new = Stack::new(US, 0);
        assert_eq!(
            sent(|w| new.ping(0, SERVER, 1, w)).0,
            Err(SendError::NotConnected)
        );
    }

    #[test]
    fn answers_questions_and_echo_requests() {
        let mut stack = connected();
        let (_, frames) =
            sent(|w| stack.receive(5, &arp(false, SERVER, GIVEN), w) == Event::Nothing);
        let reply = Arp::parse(Frame::parse(&frames[0]).unwrap().payload).unwrap();
        assert_eq!(
            (reply.is_answer, reply.from, reply.to),
            (true, (US, GIVEN), (THEM, SERVER))
        );
        assert!(
            sent(|w| stack.receive(5, &arp(false, SERVER, FAR), w) == Event::Nothing)
                .1
                .is_empty()
        );

        // Being asked is no reason to believe who asks, so it must ask back.
        let contents = [1; 900];
        let echo = Echo {
            is_answer: false,
            contents: &contents,
        }
        .build();
        let request = packet(SERVER, GIVEN, PROTOCOL_ICMP, echo.as_bytes());
        let (_, frames) = sent(|w| {
            assert_eq!(stack.receive(6, &request, w), Event::Nothing);
            assert_eq!(
                stack.receive(7, &arp(true, SERVER, GIVEN), w),
                Event::Nothing
            );
        });
        let reply = Packet::parse(Frame::parse(&frames[1]).unwrap().payload).unwrap();
        let echo = Echo::parse(reply.payload).unwrap();
        assert_eq!(
            (reply.to, echo.is_answer, echo.contents),
            (SERVER, true, &contents[..])
        );
    }

    #[test]
    fn a_known_neighbour_cannot_be_replaced() {
        let mut stack = connected();
        sent(|w| stack.ping(0, SERVER, 1, w)).0.unwrap();
        let _ = sent(|w| stack.receive(1, &arp(true, SERVER, GIVEN), w) == Event::Nothing);
        let from = [2, 0, 0, 0, 0, 0x66];
        let lie = Arp {
            is_answer: true,
            from: (from, SERVER),
            to: (US, GIVEN),
        }
        .build();
        let (to, kind, payload) = (US, TYPE_ARP, lie.as_bytes());
        let lie = Frame {
            to,
            from,
            kind,
            payload,
        }
        .build();
        let _ = sent(|w| stack.receive(2, lie.as_bytes(), w) == Event::Nothing);
        let (_, frames) = sent(|w| stack.ping(3, SERVER, 1, w));
        assert_eq!(Frame::parse(&frames[0]).unwrap().to, THEM);
    }

    #[test]
    fn delivers_only_correct_datagrams_for_us() {
        let mut stack = connected();
        let good = udp(FAR, GIVEN, (1000, 7), b"data!");
        let expected = Event::Datagram {
            from: FAR,
            from_port: 1000,
            to_port: 7,
            data: b"data!",
        };
        let mut receive = |bytes: &[u8]| {
            let (event, _) = sent(|w| format!("{:?}", stack.receive(9, bytes, w)));
            event == format!("{expected:?}")
        };
        assert!(receive(&good));
        // Padding is not data, and a checksum of zero means none.
        assert!(receive(&[&good[..], &[9; 20]].concat()));
        let mut unchecked = good.clone();
        unchecked[14 + 20 + 6..14 + 20 + 8].fill(0);
        assert!(receive(&unchecked));
        // Any change must be noticed. The ports and data by one checksum, the
        // header by another, and the sender's hardware address does not matter.
        for at in (0..6).chain(12..good.len()) {
            for bit in 0..8 {
                let mut bad = good.clone();
                bad[at] ^= 1 << bit;
                assert!(!receive(&bad), "byte {at} bit {bit}");
            }
        }
        for length in 0..good.len() {
            assert!(!receive(&good[..length]));
        }
        for (from, to) in [
            (FAR, FAR),
            (FAR, [255; 4].into()),
            (GIVEN, GIVEN),
            ([224, 0, 0, 1].into(), GIVEN),
        ] {
            assert!(!receive(&udp(from, to, (1000, 7), b"data!")));
        }
        // A fragment, with a correct header checksum.
        let mut fragment = good.clone();
        fragment[14 + 6] = 0x20;
        let sum = packet::word(&fragment, 14 + 10) - 0x2000;
        fragment[14 + 10..14 + 12].copy_from_slice(&sum.to_be_bytes());
        assert!(!receive(&fragment));
    }

    #[test]
    fn survives_damaged_frames() {
        // xorshift, so that failures repeat.
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        let mut random = |limit: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % limit as u64) as usize
        };
        let mut stack = connected();
        let echo = Echo {
            is_answer: false,
            contents: b"1234567",
        }
        .build();
        let mut searching = Stack::new(US, 0);
        let (_, frames) = sent(|w| searching.tick(0, w));
        let offer = answer(dhcp_part(&frames[0]), 2, GIVEN, GOOD);
        let samples = [
            arp(false, SERVER, GIVEN),
            arp(true, SERVER, GIVEN),
            packet(SERVER, GIVEN, PROTOCOL_ICMP, echo.as_bytes()),
            udp(SERVER, GIVEN, (1, 2), b"hello"),
            udp(SERVER, Ipv4Addr::BROADCAST, (67, 68), &offer),
        ];
        for round in 0..200_000u64 {
            let mut bytes = samples[random(samples.len())].clone();
            for _ in 0..1 + random(4) {
                let at = random(bytes.len());
                bytes[at] = random(256) as u8;
            }
            // Half of them with a correct header, to get further.
            if random(2) == 0 && bytes[12..14] == [8, 0] {
                let mut sum = [0; 2];
                bytes[24..26].fill(0);
                let header: u32 = bytes[14..34]
                    .chunks(2)
                    .map(|p| packet::word(p, 0) as u32)
                    .sum();
                let folded = (header & 0xFFFF) + (header >> 16);
                sum.copy_from_slice(
                    &(!(folded as u16).wrapping_add((folded >> 16) as u16)).to_be_bytes(),
                );
                bytes[24..26].copy_from_slice(&sum);
                bytes[40..42].fill(0);
            }
            bytes.truncate(random(bytes.len() + 1).max(random(bytes.len() + 1)));
            let _ = sent(|w| {
                let _ = stack.receive(round, &bytes, w);
                let _ = searching.receive(round, &bytes, w);
                stack.tick(round, w);
                searching.tick(round, w);
            });
        }
        // It must still work afterwards.
        if stack.config().is_some() {
            sent(|w| stack.ping(300_000, SERVER, 1, w)).0.unwrap();
        }
    }
}
