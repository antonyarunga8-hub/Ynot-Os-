//! The PC's keyboard controller, which also connects a mouse. Firmware often
//! presents USB devices in the same way.
//!
//! The interrupt handler only stores what arrives. Threads turn it into
//! messages for whichever program holds the other end of a channel.

use crate::process::Endpoint;
use crate::sync::InterruptLock;
use crate::{cpu, interrupts, ioapic, keyboard, mouse, thread};
use core::sync::atomic::{AtomicBool, Ordering};
use ynot_kernel_core::scheduler::ThreadId;

const DATA: u16 = 0x60;
const STATUS: u16 = 0x64;
const COMMAND: u16 = 0x64;

const OUTPUT_FULL: u8 = 1 << 0;
const INPUT_FULL: u8 = 1 << 1;
const FROM_MOUSE: u8 = 1 << 5;

const KEYBOARD_LINE: u8 = 1;
const MOUSE_LINE: u8 = 12;

/// Holds what a device sent until a thread takes it. Used by the interrupt
/// handler, so it must not allocate.
pub trait Buffer {
    type Item;
    fn push(&mut self, byte: u8);
    fn pop(&mut self) -> Option<Self::Item>;
}

struct State<B> {
    buffer: B,
    /// The thread that wants to know about new bytes.
    waiter: Option<ThreadId>,
}

/// One of the two devices.
pub struct Port<B> {
    ready: AtomicBool,
    state: InterruptLock<State<B>>,
}

impl<B: Buffer> Port<B> {
    pub const fn new(buffer: B) -> Self {
        Self {
            ready: AtomicBool::new(false),
            state: InterruptLock::new(State {
                buffer,
                waiter: None,
            }),
        }
    }

    /// Waits for input. `None` if there is no device, or once the client has
    /// closed its end.
    pub fn next(&self, client: &Endpoint) -> Option<B::Item> {
        if !self.ready.load(Ordering::Relaxed) {
            return None;
        }
        loop {
            {
                let mut state = self.state.lock();
                if let Some(item) = state.buffer.pop() {
                    return Some(item);
                }
                state.waiter = Some(thread::current());
            }
            // Both input and a closing channel end this wait.
            if !client.watch() {
                return None;
            }
            thread::block();
        }
    }

    fn wake(&self) {
        let waiter = self.state.lock().waiter.take();
        if let Some(waiter) = waiter {
            thread::wake(waiter);
        }
    }
}

fn status() -> u8 {
    // SAFETY: reading the controller's status has no side effects.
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
    // SAFETY: only the setup below uses this, with valid commands.
    unsafe { cpu::out8(port, value) };
    Ok(())
}

fn receive() -> Result<u8, &'static str> {
    wait(OUTPUT_FULL, true)?;
    // SAFETY: a byte is ready, and reading it only removes it.
    Ok(unsafe { cpu::in8(DATA) })
}

/// Sends a command to one device. The other can be sending at the same time, and
/// what it says is dropped.
fn command(value: u8, to_mouse: bool) -> Result<(), &'static str> {
    const ACCEPTED: u8 = 0xFA;
    if to_mouse {
        send(COMMAND, 0xD4)?;
    }
    send(DATA, value)?;
    for _ in 0..64 {
        wait(OUTPUT_FULL, true).map_err(|_| "it did not answer")?;
        let is_from_mouse = status() & FROM_MOUSE != 0;
        if receive()? == ACCEPTED && is_from_mouse == to_mouse {
            return Ok(());
        }
    }
    Err("it did not accept a command")
}

fn init_controller() -> Result<(), &'static str> {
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
    // Both interrupts, both clocks, and translation to scan code set 1.
    send(DATA, configuration & !0b11_0000 | 0b100_0011)
}

fn init_keyboard() -> Result<(), &'static str> {
    send(COMMAND, 0xAE)?;
    command(0xF4, false)?; // start sending keys
    ioapic::route(KEYBOARD_LINE, interrupts::PS2)
}

fn init_mouse() -> Result<(), &'static str> {
    send(COMMAND, 0xA8)?;
    let started = command(0xF6, true) // default settings
        .and_then(|()| command(0xF4, true)) // start sending movements
        .and_then(|()| ioapic::route(MOUSE_LINE, interrupts::PS2));
    if started.is_err() {
        send(COMMAND, 0xA7)?;
    }
    started
}

/// Sets up the controller, and then each device, which can fail on its own.
/// Returns the results for the keyboard and for the mouse.
pub fn init() -> [Result<(), &'static str>; 2] {
    let controller = init_controller();
    let keyboard = controller.and_then(|()| init_keyboard());
    let mouse = controller.and_then(|()| init_mouse());
    keyboard::PORT
        .ready
        .store(keyboard.is_ok(), Ordering::Relaxed);
    mouse::PORT.ready.store(mouse.is_ok(), Ordering::Relaxed);
    if controller.is_ok() {
        // A byte that came too early would keep others from interrupting.
        on_interrupt();
    }
    [keyboard, mouse]
}

/// Called by the interrupt handler, for both devices.
pub fn on_interrupt() {
    for _ in 0..16 {
        let status = status();
        if status & OUTPUT_FULL == 0 {
            break;
        }
        // SAFETY: a byte is ready, and reading it only removes it.
        let byte = unsafe { cpu::in8(DATA) };
        if status & FROM_MOUSE == 0 {
            keyboard::PORT.state.lock().buffer.push(byte);
        } else {
            mouse::PORT.state.lock().buffer.push(byte);
        }
    }
    keyboard::PORT.wake();
    mouse::PORT.wake();
}
