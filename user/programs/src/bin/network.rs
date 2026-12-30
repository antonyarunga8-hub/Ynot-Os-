//! The network service. Gets the network card in its first message, then serves
//! its clients until every one has gone. `ynot_abi::network` describes the
//! messages, and the `ynot-net` crate speaks the protocols.
//!
//! Neither clients nor other machines are trusted. The service never waits for
//! a client, and drops any that breaks the rules.
#![no_std]
#![no_main]

use core::net::Ipv4Addr;
use ynot_net::{Event, SendError, Stack};
use ynot_user::abi::devices::MAX_FRAME;
use ynot_user::abi::network::{Datagram, MAX_DATAGRAM, NetworkError, NetworkRequest, Status};
use ynot_user::abi::{Error, MAX_MESSAGE};
use ynot_user::{
    Handle, channel, close, poll_for, print, receive, receive_handle, send, time, try_send,
};

ynot_user::program!(main);

const MAX_PORTS: usize = 16;
/// Ports from here on are given to clients that do not care which they get.
const FIRST_FREE_PORT: u16 = 49152;
const PING_TIMEOUT: u64 = 1000;

#[derive(Clone, Copy)]
struct Port {
    number: u16,
    client: Handle,
}

/// A request that waits for another machine.
struct Ping {
    address: Ipv4Addr,
    started: u64,
}

struct Service {
    card: Handle,
    stack: Stack,
    /// Who can use the network. `None` once it has gone.
    client: Option<Handle>,
    ports: [Option<Port>; MAX_PORTS],
    ping: Option<Ping>,
    /// Identifies the last echo request.
    sequence: u16,
}

/// The card is gone.
struct Gone;

fn main(first: Option<Handle>) -> u32 {
    let Some(client) = first else {
        return 1;
    };
    let Ok((_, Some(card))) = receive_handle(client, &mut [0; MAX_MESSAGE]) else {
        return 2;
    };
    let mut hardware = [0; MAX_FRAME];
    let Ok(hardware) = receive(card, &mut hardware) else {
        print!("there is no network card");
        return 0;
    };
    let Ok(hardware) = hardware.try_into() else {
        return 3;
    };
    let mut service = Service {
        card,
        stack: Stack::new(hardware, time()),
        client: Some(client),
        ports: [None; MAX_PORTS],
        ping: None,
        sequence: 0,
    };
    match service.run() {
        Ok(()) => 0,
        Err(Gone) => 4,
    }
}

/// Hands a frame to the card. Its driver never waits for us, so this is quick.
/// That the card has gone is noticed when receiving from it.
fn transmit(card: Handle) -> impl FnMut(&[u8]) {
    move |frame| {
        let _ = send(card, frame);
    }
}

fn code(error: SendError) -> NetworkError {
    match error {
        SendError::NotConnected => NetworkError::NotConnected,
        SendError::Unreachable => NetworkError::Unreachable,
        SendError::TooLong => NetworkError::BadRequest,
    }
}

impl Service {
    fn run(&mut self) -> Result<(), Gone> {
        while self.client.is_some() || self.ports.iter().any(Option::is_some) {
            let now = time();
            if self.stack.tick(now, &mut transmit(self.card)) {
                self.report();
            }
            let mut next = self.stack.next();
            if let Some(ping) = &self.ping {
                next = next.min(ping.started + PING_TIMEOUT);
            }

            // Requests are answered in order, so none is read during a ping.
            let mut handles = [self.card; 2 + MAX_PORTS];
            let client = self.client.filter(|_| self.ping.is_none());
            handles[1] = client.unwrap_or(self.card);
            for (handle, port) in handles[2..].iter_mut().zip(&self.ports) {
                *handle = port.map_or(self.card, |port| port.client);
            }
            let ready = poll_for(&handles, next.saturating_sub(now)).map_err(|_| Gone)?;
            let is_ready = |index: usize| ready >> index & 1 != 0;
            if is_ready(0) {
                self.receive_frame()?;
            }
            if let Some(client) = client.filter(|_| is_ready(1)) {
                self.serve(client);
            }
            for index in 0..MAX_PORTS {
                if let Some(port) = self.ports[index].filter(|_| is_ready(2 + index))
                    && self.forward(port).is_err()
                {
                    let _ = close(port.client);
                    self.ports[index] = None;
                }
            }
            self.expire_ping();
        }
        Ok(())
    }

    fn report(&self) {
        match self.stack.config() {
            Some(config) => print!("address {}/{}", config.address, config.prefix),
            None => print!("lost the address"),
        }
    }

    fn receive_frame(&mut self) -> Result<(), Gone> {
        let mut buffer = [0; MAX_FRAME];
        let frame = receive(self.card, &mut buffer).map_err(|_| Gone)?;
        let now = time();
        match self.stack.receive(now, frame, &mut transmit(self.card)) {
            Event::Nothing => {}
            Event::AddressChanged => self.report(),
            Event::EchoAnswer { from, sequence } => {
                let answered = |ping: &mut Ping| ping.address == from && sequence == self.sequence;
                if let Some(ping) = self.ping.take_if(answered) {
                    let [a, b, c, d] = ((now - ping.started) as u32).to_le_bytes();
                    self.answer(&[0, a, b, c, d]);
                }
            }
            Event::Datagram {
                from,
                from_port,
                to_port,
                data,
            } => {
                let mut ports = self.ports.iter().flatten();
                if let Some(port) = ports.find(|port| port.number == to_port) {
                    let datagram = Datagram {
                        address: from,
                        port: from_port,
                        data,
                    };
                    if let Some(message) = datagram.encode(&mut [0; MAX_DATAGRAM]) {
                        // A client that is too slow loses it, as networks may.
                        let _ = try_send(port.client, message, None);
                    }
                }
            }
        }
        Ok(())
    }

    /// Answers the client, or drops it if it does not take its answers.
    fn answer(&mut self, message: &[u8]) {
        if let Some(client) = self.client
            && try_send(client, message, None).is_err()
        {
            self.drop_client();
        }
    }

    fn drop_client(&mut self) {
        if let Some(client) = self.client.take() {
            let _ = close(client);
        }
        self.ping = None;
    }

    fn expire_ping(&mut self) {
        let is_over = |ping: &mut Ping| time() >= ping.started + PING_TIMEOUT;
        if self.ping.take_if(is_over).is_some() {
            self.answer(&[NetworkError::NoReply as u8]);
        }
    }

    fn serve(&mut self, client: Handle) {
        let mut buffer = [0; MAX_MESSAGE];
        let Ok(message) = receive(client, &mut buffer) else {
            return self.drop_client();
        };
        let result = match NetworkRequest::decode(message) {
            Some(NetworkRequest::Status) => {
                let config = self.stack.config();
                let status = Status {
                    hardware: self.stack.hardware(),
                    address: config.map(|config| config.address),
                    prefix: config.map_or(0, |config| config.prefix),
                    gateway: config.and_then(|config| config.gateway),
                };
                let mut answer = [0; 1 + Status::SIZE];
                answer[1..].copy_from_slice(&status.encode());
                return self.answer(&answer);
            }
            Some(NetworkRequest::Ping { address }) => self.start_ping(address),
            Some(NetworkRequest::Open { port }) => self.open(client, port),
            None => Err(NetworkError::BadRequest),
        };
        if let Err(error) = result {
            self.answer(&[error as u8]);
        }
    }

    fn start_ping(&mut self, address: Ipv4Addr) -> Result<(), NetworkError> {
        let started = time();
        self.sequence = self.sequence.wrapping_add(1);
        let wire = &mut transmit(self.card);
        let sent = self.stack.ping(started, address, self.sequence, wire);
        sent.map_err(code)?;
        self.ping = Some(Ping { address, started });
        Ok(())
    }

    fn open(&mut self, client: Handle, wanted: u16) -> Result<(), NetworkError> {
        let ports = &self.ports;
        let is_used = |number| ports.iter().flatten().any(|port| port.number == number);
        let number = match wanted {
            0 => (FIRST_FREE_PORT..).find(|number| !is_used(*number)),
            wanted => Some(wanted).filter(|number| !is_used(*number)),
        };
        let number = number.ok_or(NetworkError::PortInUse)?;
        let free = self.ports.iter_mut().find(|port| port.is_none());
        let free = free.ok_or(NetworkError::TooMany)?;
        let (ours, theirs) = channel().map_err(|_| NetworkError::TooMany)?;
        let [low, high] = number.to_le_bytes();
        if try_send(client, &[0, low, high], Some(theirs)).is_err() {
            let _ = close(ours);
            let _ = close(theirs);
            self.drop_client();
            return Ok(());
        }
        *free = Some(Port {
            number,
            client: ours,
        });
        Ok(())
    }

    /// Sends what a client put into its port. Fails if the port must close.
    fn forward(&mut self, port: Port) -> Result<(), Error> {
        let mut buffer = [0; MAX_MESSAGE];
        let message = receive(port.client, &mut buffer)?;
        let datagram = Datagram::decode(message).ok_or(Error::TooLong)?;
        let to = (datagram.address, datagram.port);
        let wire = &mut transmit(self.card);
        // If there is no way to send it, it is lost, as on any network.
        let _ = self
            .stack
            .send_datagram(time(), port.number, to, datagram.data, wire);
        Ok(())
    }
}
