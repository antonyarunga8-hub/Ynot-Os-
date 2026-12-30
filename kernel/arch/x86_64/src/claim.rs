//! Claiming memory for programs without taking what the kernel needs.

use crate::{heap, memory, thread};
use core::sync::atomic::{AtomicBool, Ordering};
use ynot_abi::Error;

/// The right to claim memory for programs. Only one thread has it at a time, so
/// that free memory is not counted twice. The holder must not wait for others.
pub struct Claim(());

static IS_TAKEN: AtomicBool = AtomicBool::new(false);

impl Claim {
    pub fn begin() -> Self {
        while IS_TAKEN.swap(true, Ordering::Acquire) {
            thread::yield_now();
        }
        Self(())
    }

    /// Whether so many frames can be allocated. The kernel cannot do without
    /// memory, so what its heap may still need stays out of reach, with 4 MiB
    /// more for stacks, page tables and drivers.
    pub fn check(&self, frames: usize) -> Result<(), Error> {
        if memory::stats().free < frames + heap::frames_to_limit() + 1024 {
            return Err(Error::OutOfMemory);
        }
        Ok(())
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        IS_TAKEN.store(false, Ordering::Release);
    }
}
