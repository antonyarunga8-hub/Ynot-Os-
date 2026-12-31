//! Sends the movements and clicks of the PS/2 mouse to a program.

use crate::process::Endpoint;
use crate::ps2::{Buffer, Port};
use ynot_abi::devices::MouseEvent;
use ynot_kernel_core::mouse::{Decoder, Queue};

/// Decodes at once, because movements can only be added up after that.
pub struct Movements {
    decoder: Decoder,
    queue: Queue,
}

pub static PORT: Port<Movements> = Port::new(Movements {
    decoder: Decoder::new(),
    queue: Queue::new(),
});

impl Buffer for Movements {
    type Item = MouseEvent;

    fn push(&mut self, byte: u8) {
        if let Some(event) = self.decoder.feed(byte) {
            self.queue.push(event);
        }
    }

    fn pop(&mut self) -> Option<MouseEvent> {
        self.queue.pop()
    }
}

/// Sends mouse events until the other end closes. Without a mouse, it closes
/// the channel at once.
pub fn serve(client: Endpoint) {
    while let Some(event) = PORT.next(&client) {
        if client.send(event.encode().into()).is_err() {
            return;
        }
    }
}
