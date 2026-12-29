//! Reports the result of an automated boot to QEMU's `isa-debug-exit` device.

use crate::cpu;
use core::sync::atomic::{AtomicBool, Ordering};
use ynot_kernel_core::cmdline::CommandLine;

const PORT: u16 = 0xF4;

/// QEMU exits with status `(value << 1) | 1`.
#[derive(Clone, Copy)]
#[repr(u32)]
pub enum Outcome {
    Success = 0x10,
    Failure = 0x11,
}

static ENABLED: AtomicBool = AtomicBool::new(false);

/// Opt-in, because on real hardware the port could belong to anything.
pub fn configure(cmdline: &CommandLine<'_>) {
    ENABLED.store(cmdline.get("exit") == Some("qemu"), Ordering::Relaxed);
}

pub fn exit_if_requested(outcome: Outcome) {
    if ENABLED.load(Ordering::Relaxed) {
        // SAFETY: the command line states that this port is the QEMU device.
        unsafe { cpu::out32(PORT, outcome as u32) }
    }
}
