//! Sends the keys of the PS/2 keyboard to a program.

use crate::process::Endpoint;
use crate::ps2::{Buffer, Port};
use ynot_kernel_core::keyboard::Decoder;

const SIZE: usize = 64;

pub struct Bytes {
    bytes: [u8; SIZE],
    start: usize,
    length: usize,
}

pub static PORT: Port<Bytes> = Port::new(Bytes {
    bytes: [0; SIZE],
    start: 0,
    length: 0,
});

impl Buffer for Bytes {
    type Item = u8;

    /// Drops the byte if nobody has been reading.
    fn push(&mut self, byte: u8) {
        if self.length < SIZE {
            self.bytes[(self.start + self.length) % SIZE] = byte;
            self.length += 1;
        }
    }

    fn pop(&mut self) -> Option<u8> {
        self.length = self.length.checked_sub(1)?;
        let byte = self.bytes[self.start];
        self.start = (self.start + 1) % SIZE;
        Some(byte)
    }
}

/// Sends key events until the other end closes. Without a keyboard, it closes
/// the channel at once.
pub fn serve(client: Endpoint) {
    let mut decoder = Decoder::default();
    while let Some(byte) = PORT.next(&client) {
        if let Some(event) = decoder.feed(byte)
            && client.send(event.encode().into()).is_err()
        {
            return;
        }
    }
}
