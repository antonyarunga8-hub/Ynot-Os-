//! Kernel log: serial port and, when there is one, the screen.

use crate::framebuffer::LinearFramebuffer;
use crate::serial::Serial;
use core::fmt::{self, Write};
use ynot_boot_protocol::BootInfo;
use ynot_kernel_core::console::Console;
use ynot_kernel_core::sync::SpinLock;

struct Log {
    serial: Serial,
    screen: Option<Console<LinearFramebuffer>>,
}

static LOG: SpinLock<Log> = SpinLock::new(Log {
    serial: Serial::absent(),
    screen: None,
});

pub fn init_serial() {
    LOG.lock().serial = Serial::init();
}

/// # Safety
/// As for [`LinearFramebuffer::from_boot_info`].
pub unsafe fn init_screen(info: &BootInfo) {
    // SAFETY: guaranteed by the caller.
    let framebuffer = unsafe { LinearFramebuffer::from_boot_info(info) };
    LOG.lock().screen = framebuffer.and_then(Console::new);
}

/// Never blocks: a fault can interrupt code that holds the lock, and waiting
/// for it then would hide the fault. Such output goes to serial only.
pub fn write(args: fmt::Arguments<'_>) {
    // The sinks themselves never return an error.
    let _ = match LOG.try_lock() {
        Some(mut log) => {
            let _ = log.serial.write_fmt(args);
            log.screen.as_mut().map_or(Ok(()), |s| s.write_fmt(args))
        }
        None => Serial::assume_ready().write_fmt(args),
    };
}

#[macro_export]
macro_rules! info {
    ($area:literal, $($arg:tt)*) => {
        $crate::log::write(format_args!("[info ] {}: {}\n", $area, format_args!($($arg)*)))
    };
}

#[macro_export]
macro_rules! error {
    ($area:literal, $($arg:tt)*) => {
        $crate::log::write(format_args!("[error] {}: {}\n", $area, format_args!($($arg)*)))
    };
}
