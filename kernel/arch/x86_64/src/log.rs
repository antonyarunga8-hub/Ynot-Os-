//! Kernel log: serial port and, when there is one, the screen.

use crate::framebuffer::LinearFramebuffer;
use crate::serial::Serial;
use crate::sync::KernelLock;
use core::fmt::{self, Write};
use ynot_abi::devices::screen;
use ynot_boot_protocol::BootInfo;
use ynot_text::{Console, Surface, scale_for};

struct Log {
    serial: Serial,
    screen: Option<Console<LinearFramebuffer>>,
    /// A program is using the screen, so log lines go to serial only.
    lent: bool,
}

static LOG: KernelLock<Log> = KernelLock::new(Log {
    serial: Serial::absent(),
    screen: None,
    lent: false,
});

pub fn init_serial() {
    LOG.lock().serial = Serial::init();
}

/// # Safety
/// As for [`LinearFramebuffer::from_boot_info`].
pub unsafe fn init_screen(info: &BootInfo) {
    // SAFETY: guaranteed by the caller.
    let framebuffer = unsafe { LinearFramebuffer::from_boot_info(info) };
    LOG.lock().screen = framebuffer.and_then(|surface| {
        let scale = scale_for(surface.width());
        Console::new(surface, scale)
    });
}

pub fn has_screen() -> bool {
    LOG.lock().screen.is_some()
}

pub fn screen_size() -> Option<(u32, u32)> {
    let mut log = LOG.lock();
    let surface = log.screen.as_mut()?.surface();
    Some((surface.width() as u32, surface.height() as u32))
}

/// Text stays off the screen, until uncovered, to make room for a picture.
pub fn cover_text() {
    if let Some(screen) = &mut LOG.lock().screen {
        screen.cover();
    }
}

/// Draws the text again, unless it is on the screen already.
pub fn uncover_text() {
    if let Some(screen) = &mut LOG.lock().screen {
        screen.uncover();
    }
}

/// Draws part of a row of a picture, four bytes for each pixel.
pub fn draw_pixels(x: usize, y: usize, pixels: &[u8]) {
    if let Some(screen) = &mut LOG.lock().screen {
        screen.surface().draw_row(x, y, pixels.as_chunks().0);
    }
}

/// Clears the screen for a program and keeps log lines away from it.
pub fn lend_screen() {
    let mut log = LOG.lock();
    log.lent = true;
    if let Some(screen) = &mut log.screen {
        screen.write_text(&[screen::CLEAR]);
    }
}

impl Log {
    /// Shows log lines on the text screen again.
    fn end_loan(&mut self) {
        if core::mem::take(&mut self.lent)
            && let Some(screen) = &mut self.screen
        {
            screen.finish_line();
        }
    }
}

/// The program that wrote text has gone. A picture stays.
pub fn return_screen() {
    LOG.lock().end_loan();
}

/// Takes the screen from every program, to report a crash. Never blocks, because
/// the crash can have interrupted whoever holds the lock.
pub fn reclaim_screen() {
    if let Some(mut log) = LOG.try_lock() {
        if let Some(screen) = &mut log.screen {
            screen.uncover();
        }
        log.end_loan();
    }
}

/// Draws text from the program that the screen is lent to.
pub fn draw(text: &[u8]) {
    if let Some(screen) = &mut LOG.lock().screen {
        screen.write_text(text);
    }
}

/// Never blocks: a fault can interrupt code that holds the lock, and waiting
/// for it then would hide the fault. Such output goes to serial only.
pub fn write(args: fmt::Arguments<'_>) {
    // The sinks themselves never return an error.
    let _ = match LOG.try_lock() {
        Some(mut log) => {
            let _ = log.serial.write_fmt(args);
            let lent = log.lent;
            match &mut log.screen {
                Some(screen) if !lent => screen.write_fmt(args),
                _ => Ok(()),
            }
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
