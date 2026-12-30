//! PS/2 keyboard, and the USB keyboards that firmware presents as one.
//!
//! The interrupt handler only stores bytes. A thread turns them into messages
//! for whichever program holds the other end of the channel.

use crate::process::Endpoint;
use crate::sync::InterruptLock;
use crate::{cpu, interrupts, ioapic, thread};
use core::sync::atomic::{AtomicBool, Ordering};
use ynot_kernel_core::keyboard::Decoder;
use ynot_kernel_core::scheduler::ThreadId;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;

const OUTPUT_FULL: u8 = 1 << 0;
const INPUT_FULL: u8 = 1 << 1;
const FROM_MOUSE: u8 = 1 << 5;

const LINE: u8 = 1;
const BUFFER: usize = 64;

struct Input {
    bytes: [u8; BUFFER],
    start: usize,
    length: usize,
    /// The thread that wants to know about new bytes.
    waiter: Option<ThreadId>,
}

static READY: AtomicBool = AtomicBool::new(false);

static INPUT: InterruptLock<Input> = InterruptLock::new(Input {
    bytes: [0; BUFFER],
    start: 0,
    length: 0,
    waiter: None,
});

impl Input {
    /// Drops the byte if nobody has been reading.
    fn push(&mut self, byte: u8) {
        if self.length < BUFFER {
            self.bytes[(self.start + self.length) % BUFFER] = byte;
            self.length += 1;
        }
    }

    fn pop(&mut self) -> Option<u8> {
        self.length = self.length.checked_sub(1)?;
        let byte = self.bytes[self.start];
        self.start = (self.start + 1) % BUFFER;
        Some(byte)
    }
}

fn status() -> u8 {
    // SAFETY: reading the keyboard controller's status has no side effects.
    unsafe { cpu::in8(STATUS) }
}

/// Waits a bounded time for a status bit to reach a value.
fn wait(bit: u8, set: bool) -> Result<(), &'static str> {
    for _ in 0..100_000 {
        if (status() & bit != 0) == set {
            return Ok(());
        }
    }
    Err("the keyboard controller does not respond")
}

fn send(port: u16, value: u8) -> Result<(), &'static str> {
    wait(INPUT_FULL, false)?;
    // SAFETY: only the callers in `init` use this, with valid commands.
    unsafe { cpu::out8(port, value) };
    Ok(())
}

fn receive() -> Result<u8, &'static str> {
    wait(OUTPUT_FULL, true)?;
    // SAFETY: a byte is ready, and reading it only removes it.
    Ok(unsafe { cpu::in8(DATA) })
}

/// Sets up the controller and starts receiving keys.
pub fn init() -> Result<(), &'static str> {
    // An absent controller reads as all ones.
    if status() == 0xFF {
        return Err("there is no keyboard controller");
    }
    send(COMMAND, 0xAD)?; // disconnect the keyboard
    send(COMMAND, 0xA7)?; // and the mouse
    for _ in 0..16 {
        if status() & OUTPUT_FULL == 0 {
            break;
        }
        receive()?;
    }
    send(COMMAND, 0xAA)?;
    if receive()? != 0x55 {
        return Err("the keyboard controller failed its self-test");
    }
    send(COMMAND, 0x20)?;
    let configuration = receive()?;
    send(COMMAND, 0x60)?;
    // Keyboard interrupts and translation to scan code set 1 on, mouse
    // interrupts off, keyboard clock on.
    send(DATA, configuration & !0b1_0010 | 0b100_0001)?;
    send(COMMAND, 0xAE)?;
    send(DATA, 0xF4)?; // start sending keys
    if receive()? != 0xFA {
        return Err("no keyboard answered");
    }
    ioapic::route(LINE, interrupts::KEYBOARD)?;
    READY.store(true, Ordering::Relaxed);
    Ok(())
}

/// Called by the interrupt handler.
pub fn on_interrupt() {
    let mut input = INPUT.lock();
    for _ in 0..16 {
        let status = status();
        if status & OUTPUT_FULL == 0 {
            break;
        }
        // SAFETY: a byte is ready, and reading it only removes it.
        let byte = unsafe { cpu::in8(DATA) };
        if status & FROM_MOUSE == 0 {
            input.push(byte);
        }
    }
    let waiter = input.waiter.take();
    drop(input);
    if let Some(waiter) = waiter {
        thread::wake(waiter);
    }
}

/// Sends key events until the other end closes. Without a keyboard, it closes
/// the channel at once.
pub fn serve(client: Endpoint) {
    if !READY.load(Ordering::Relaxed) {
        return;
    }
    let mut decoder = Decoder::default();
    loop {
        let byte = {
            let mut input = INPUT.lock();
            let byte = input.pop();
            if byte.is_none() {
                input.waiter = Some(thread::current());
            }
            byte
        };
        match byte.map(|byte| decoder.feed(byte)) {
            Some(Some(event)) => {
                if client.send(event.encode().into()).is_err() {
                    return;
                }
            }
            Some(None) => {}
            // Both a key and a closing channel end this wait.
            None if client.watch() => thread::block(),
            None => return,
        }
    }
}
