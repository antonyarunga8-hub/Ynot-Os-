//! Sends every message back, until the other end closes.
#![no_std]
#![no_main]

use ynot_user::abi::{Error, MAX_MESSAGE};
use ynot_user::{Handle, receive, send};

ynot_user::program!(main);

fn main(channel: Option<Handle>) -> u32 {
    let Some(channel) = channel else {
        return 1;
    };
    let mut buffer = [0; MAX_MESSAGE];
    loop {
        match receive(channel, &mut buffer) {
            Ok(message) => {
                if send(channel, message).is_err() {
                    return 0;
                }
            }
            Err(Error::Closed) => return 0,
            Err(_) => return 2,
        }
    }
}
