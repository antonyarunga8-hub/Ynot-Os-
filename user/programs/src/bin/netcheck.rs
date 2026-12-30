//! Replaces `init` in a test image. Uses the network service well and badly,
//! with `tools/peer.py` as the only other machine on the network.
#![no_std]
#![no_main]

use core::net::Ipv4Addr;
use ynot_user::abi::devices::init;
use ynot_user::abi::network::{Datagram, MAX_DATA, MAX_DATAGRAM, NetworkError};
use ynot_user::abi::{Error, ExitStatus};
use ynot_user::network::{open_port, ping, receive_datagram, send_datagram, status};
use ynot_user::{
    Handle, channel, close, poll_for, print, receive, send, send_handle, start, time, wait,
};

ynot_user::program!(main);

const PEER: Ipv4Addr = Ipv4Addr::new(10, 7, 0, 1);
const OURS: Ipv4Addr = Ipv4Addr::new(10, 7, 0, 20);
/// Sends back whatever it gets.
const ECHO: u16 = 7;
/// Sends damaged and hostile frames when it gets anything, then one datagram.
const ATTACK: u16 = 666;
/// Sends far more datagrams than a port holds.
const FLOOD: u16 = 700;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match run(launcher) {
        Ok(()) => {
            print!("network test passed");
            0
        }
        Err(problem) => {
            print!("NETWORK FAILED: {problem}");
            2
        }
    }
}

fn check(good: bool, problem: &'static str) -> Result<(), &'static str> {
    if good { Ok(()) } else { Err(problem) }
}

fn run(launcher: Handle) -> Result<(), &'static str> {
    check_time()?;
    let setup = |_: Error| "the service did not start";
    let (service, theirs) = channel().map_err(setup)?;
    let process = start(launcher, "network", Some(theirs)).map_err(setup)?;
    // The peer keeps quiet at first.
    send_handle(service, b"", Handle(init::NETWORK)).map_err(setup)?;
    let early = status(service).map_err(|_| "no status")?;
    check(early.address.is_none(), "an address came from nowhere")?;
    check(
        ping(service, PEER) == Err(NetworkError::NotConnected),
        "a ping without an address",
    )?;

    let deadline = time() + 20_000;
    let status = loop {
        let status = status(service).map_err(|_| "no status")?;
        if status.address.is_some() {
            break status;
        }
        check(time() < deadline, "no address was assigned")?;
        let _ = poll_for(&[], 100);
    };
    check(
        (status.address, status.prefix, status.gateway) == (Some(OURS), 24, Some(PEER)),
        "the address was wrong",
    )?;

    check(ping(service, PEER).is_ok(), "the peer did not reply")?;
    let started = time();
    let silent = ping(service, Ipv4Addr::new(10, 7, 0, 99));
    let took = time() - started;
    check(
        silent == Err(NetworkError::NoReply),
        "a missing machine replied",
    )?;
    check(
        (900..5000).contains(&took),
        "a ping ended at the wrong time",
    )?;
    check(
        ping(service, Ipv4Addr::BROADCAST) == Err(NetworkError::Unreachable),
        "a ping to everyone",
    )?;
    check_ports(service)?;
    check_flood(service)?;
    check_attack(service)?;

    // Breaking the rules closes a port, but not the service.
    let (_, port) = open_port(service, 0).map_err(|_| "no port")?;
    let _ = send(port, b"bad");
    let closed = receive(port, &mut [0; 8]) == Err(Error::Closed);
    check(closed, "a bad datagram was accepted")?;
    let _ = send(service, b"nonsense");
    let refused = receive(service, &mut [0; 8]) == Ok(&[NetworkError::BadRequest as u8]);
    check(refused, "a bad request was accepted")?;

    close(service).map_err(|_| "the service did not close")?;
    let ended = wait(process) == Ok(ExitStatus::Exited(0));
    check(ended, "the service did not end")
}

fn check_time() -> Result<(), &'static str> {
    let (own, other) = channel().map_err(|_| "no channel")?;
    for wanted in [0, 5, 200] {
        let started = time();
        let nothing = poll_for(&[own], wanted) == Ok(0);
        let took = time() - started;
        check(nothing, "something came from nowhere")?;
        // Generous, because an emulator can be paused by its host.
        let limits = wanted..wanted + 500;
        check(limits.contains(&took), "a wait took the wrong time")?;
    }
    send(other, b"x").map_err(|_| "no message")?;
    check(
        poll_for(&[own], u64::MAX - 1) == Ok(1),
        "a message was missed",
    )?;
    let _ = close(own);
    let _ = close(other);
    Ok(())
}

fn exchange(port: Handle, to: u16, data: &[u8]) -> Result<bool, &'static str> {
    let sent = Datagram {
        address: PEER,
        port: to,
        data,
    };
    send_datagram(port, &sent).map_err(|_| "a datagram was refused")?;
    check(poll_for(&[port], 5000) == Ok(1), "no datagram came back")?;
    let mut buffer = [0; MAX_DATAGRAM];
    let got = receive_datagram(port, &mut buffer).map_err(|_| "a bad datagram")?;
    Ok(got == sent)
}

fn check_ports(service: Handle) -> Result<(), &'static str> {
    let (number, port) = open_port(service, 5000).map_err(|_| "no port")?;
    check(number == 5000, "the wrong port")?;
    let mut data = [0; MAX_DATA];
    for (index, byte) in data.iter_mut().enumerate() {
        *byte = (index * 7) as u8;
    }
    for length in [0, 1, 2, 17, 18, 19, 500, MAX_DATA - 1, MAX_DATA] {
        let same = exchange(port, ECHO, &data[..length])?;
        check(same, "a datagram changed on the way")?;
    }
    let again = open_port(service, 5000);
    check(
        again == Err(NetworkError::PortInUse),
        "a port was opened twice",
    )?;

    // All of them, then again once they are closed.
    for _ in 0..2 {
        let mut ports = [port; 15];
        for slot in &mut ports {
            *slot = open_port(service, 0).map_err(|_| "too few ports")?.1;
        }
        let another = open_port(service, 0);
        check(another == Err(NetworkError::TooMany), "too many ports")?;
        let each_works = exchange(ports[14], ECHO, b"last")?;
        check(each_works, "the last port did not work")?;
        for port in ports {
            close(port).map_err(|_| "a port did not close")?;
        }
        // The service sees that when it next looks.
        let _ = poll_for(&[], 100);
    }
    close(port).map_err(|_| "a port did not close")
}

/// A client that does not read must not hold up the others.
fn check_flood(service: Handle) -> Result<(), &'static str> {
    let (_, lazy) = open_port(service, 0).map_err(|_| "no port")?;
    let (_, busy) = open_port(service, 0).map_err(|_| "no port")?;
    let start = Datagram {
        address: PEER,
        port: FLOOD,
        data: b"go",
    };
    send_datagram(lazy, &start).map_err(|_| "a datagram was refused")?;
    // Long enough for all of them.
    let _ = poll_for(&[], 1000);
    check(
        exchange(busy, ECHO, b"busy")?,
        "a full port held up another",
    )?;
    check(
        ping(service, PEER).is_ok(),
        "a full port held up the service",
    )?;
    let mut buffer = [0; MAX_DATAGRAM];
    let mut held = 0;
    while poll_for(&[lazy], 0) == Ok(1) {
        receive_datagram(lazy, &mut buffer).map_err(|_| "a bad datagram")?;
        held += 1;
    }
    check((1..=8).contains(&held), "a port held the wrong number")?;
    check(
        exchange(lazy, ECHO, b"lazy")?,
        "a full port did not recover",
    )?;
    close(lazy).map_err(|_| "a port did not close")?;
    close(busy).map_err(|_| "a port did not close")
}

/// The peer sends a flood of bad frames. None may arrive, change our address or
/// stop the service.
fn check_attack(service: Handle) -> Result<(), &'static str> {
    let (_, port) = open_port(service, 6000).map_err(|_| "no port")?;
    let start = Datagram {
        address: PEER,
        port: ATTACK,
        data: b"go",
    };
    send_datagram(port, &start).map_err(|_| "a datagram was refused")?;
    check(poll_for(&[port], 30_000) == Ok(1), "the attack did not end")?;
    let mut buffer = [0; MAX_DATAGRAM];
    let got = receive_datagram(port, &mut buffer).map_err(|_| "a bad datagram")?;
    check(got.data == b"survived", "a bad frame was accepted")?;
    let status = status(service).map_err(|_| "no status")?;
    check(status.address == Some(OURS), "the address was changed")?;
    check(exchange(port, ECHO, b"after")?, "nothing worked afterwards")?;
    close(port).map_err(|_| "a port did not close")
}
