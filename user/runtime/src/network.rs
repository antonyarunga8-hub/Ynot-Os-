//! Safe access to the network service.

use crate::{Handle, close, receive, receive_handle, send};
use core::net::Ipv4Addr;
use ynot_abi::MAX_MESSAGE;
use ynot_abi::network::{
    Datagram, MAX_DATAGRAM, MAX_REQUEST, NetworkError, NetworkRequest, Status,
};

fn ask(
    service: Handle,
    request: NetworkRequest,
    buffer: &mut [u8; MAX_MESSAGE],
) -> Result<(&[u8], Option<Handle>), NetworkError> {
    let mut encoded = [0; MAX_REQUEST];
    send(service, request.encode(&mut encoded)).map_err(|_| NetworkError::NoAnswer)?;
    let answer = receive_handle(service, buffer).map_err(|_| NetworkError::NoAnswer)?;
    match answer {
        ([0, rest @ ..], given) => Ok((rest, given)),
        ([code, ..], _) => Err(NetworkError::from_code(*code)),
        ([], _) => Err(NetworkError::NoAnswer),
    }
}

pub fn status(service: Handle) -> Result<Status, NetworkError> {
    let mut buffer = [0; MAX_MESSAGE];
    let (answer, _) = ask(service, NetworkRequest::Status, &mut buffer)?;
    Status::decode(answer).ok_or(NetworkError::NoAnswer)
}

/// Waits about a second for a machine to reply. Returns the milliseconds that
/// it took, in steps of ten.
pub fn ping(service: Handle, address: Ipv4Addr) -> Result<u32, NetworkError> {
    let mut buffer = [0; MAX_MESSAGE];
    let (answer, _) = ask(service, NetworkRequest::Ping { address }, &mut buffer)?;
    let time = answer.try_into().map_err(|_| NetworkError::NoAnswer)?;
    Ok(u32::from_le_bytes(time))
}

/// Opens a UDP port, or any free one for zero. Returns its number and the
/// channel for its datagrams.
pub fn open_port(service: Handle, port: u16) -> Result<(u16, Handle), NetworkError> {
    let mut buffer = [0; MAX_MESSAGE];
    let (answer, given) = ask(service, NetworkRequest::Open { port }, &mut buffer)?;
    let given = given.ok_or(NetworkError::NoAnswer)?;
    match answer.try_into() {
        Ok(port) => Ok((u16::from_le_bytes(port), given)),
        Err(_) => {
            let _ = close(given);
            Err(NetworkError::NoAnswer)
        }
    }
}

/// Networks can lose datagrams, so success does not mean that it arrives.
pub fn send_datagram(port: Handle, datagram: &Datagram<'_>) -> Result<(), NetworkError> {
    let mut buffer = [0; MAX_DATAGRAM];
    let message = datagram.encode(&mut buffer);
    send(port, message.ok_or(NetworkError::BadRequest)?).map_err(|_| NetworkError::NoAnswer)
}

/// Waits for a datagram. Use `poll_for` first to limit how long.
pub fn receive_datagram(
    port: Handle,
    buffer: &mut [u8; MAX_DATAGRAM],
) -> Result<Datagram<'_>, NetworkError> {
    let message = receive(port, buffer).map_err(|_| NetworkError::NoAnswer)?;
    Datagram::decode(message).ok_or(NetworkError::NoAnswer)
}
