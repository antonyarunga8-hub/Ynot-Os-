//! 16550 UART on COM1: the kernel's primary diagnostic channel.

use crate::cpu::{in8, out8};
use core::fmt;

const COM1: u16 = 0x3F8;
/// Polls before giving up on a stuck transmitter, so that broken hardware can
/// slow the kernel down but never hang it.
const TRANSMIT_POLLS: u32 = 100_000;

pub struct Serial {
    present: bool,
}

impl Serial {
    /// A port that discards output until [`Self::init`] finds hardware.
    pub const fn absent() -> Self {
        Self { present: false }
    }

    /// Assumes that `init` already ran. For fault paths that cannot take the
    /// log lock; if the port is in fact absent, output is lost harmlessly.
    pub const fn assume_ready() -> Self {
        Self { present: true }
    }

    /// 115200 baud, 8N1, polled. Detects the UART with its loopback mode.
    pub fn init() -> Self {
        // SAFETY: COM1 is the architectural location of the first PC UART.
        // These registers affect only that device.
        let present = unsafe {
            out8(COM1 + 1, 0x00); // no interrupts
            out8(COM1 + 3, 0x80); // expose the divisor latch
            out8(COM1, 0x01); // divisor 1 = 115200 baud
            out8(COM1 + 1, 0x00);
            out8(COM1 + 3, 0x03); // 8 bits, no parity, one stop bit
            out8(COM1 + 2, 0xC7); // enable and clear FIFOs
            out8(COM1 + 4, 0x1E); // loopback
            out8(COM1, 0xAE);
            let echoed = in8(COM1) == 0xAE;
            out8(COM1 + 4, 0x0F); // normal operation
            echoed
        };
        Self { present }
    }

    fn send(&self, byte: u8) {
        // SAFETY: as in `init`.
        unsafe {
            for _ in 0..TRANSMIT_POLLS {
                if in8(COM1 + 5) & 0x20 != 0 {
                    break;
                }
            }
            out8(COM1, byte);
        }
    }
}

impl fmt::Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        if self.present {
            for byte in text.bytes() {
                if byte == b'\n' {
                    self.send(b'\r');
                }
                self.send(byte);
            }
        }
        Ok(())
    }
}
