//! Kernel thread stacks, each with an unmapped guard below it.

use crate::sync::KernelLock;
use crate::{memory, paging};
use alloc::vec::Vec;
use ynot_kernel_core::frames::FRAME_SIZE;
use ynot_x86_paging::Access;

pub const BASE: u64 = 0xFFFF_F000_0000_0000;
/// Address space per stack. Everything below the stack itself is guard.
const SLOT_SIZE: u64 = 64 << 10;
const STACK_SIZE: u64 = 32 << 10;
/// Bounds the address space used, and so the page tables needed.
const MAX_SLOTS: u64 = 4096;

struct Slots {
    /// Slots from here on have never been used.
    next: u64,
    free: Vec<u64>,
}

static SLOTS: KernelLock<Slots> = KernelLock::new(Slots {
    next: 0,
    free: Vec::new(),
});

pub struct Stack {
    slot: u64,
}

fn pages(slot: u64) -> impl Iterator<Item = u64> {
    let top = BASE + (slot + 1) * SLOT_SIZE;
    (top - STACK_SIZE..top).step_by(FRAME_SIZE as usize)
}

impl Stack {
    /// `None` if memory or address space has run out.
    pub fn new() -> Option<Self> {
        let slot = {
            let mut slots = SLOTS.lock();
            match slots.free.pop() {
                Some(slot) => slot,
                None if slots.next < MAX_SLOTS => {
                    slots.next += 1;
                    slots.next - 1
                }
                None => return None,
            }
        };
        for page in pages(slot) {
            let mapped = memory::allocate_frame().is_some_and(|frame| {
                // SAFETY: the frame is ours and the slot belongs to this stack.
                let result = unsafe { paging::map(page, frame.address(), Access::READ_WRITE) };
                result.is_ok() || {
                    memory::free_frame(frame).expect("frame was just allocated");
                    false
                }
            });
            if !mapped {
                release(slot, page);
                return None;
            }
        }
        Some(Self { slot })
    }

    pub fn top(&self) -> u64 {
        BASE + (self.slot + 1) * SLOT_SIZE
    }
}

/// Unmaps the pages of a slot below `end` and makes the slot available again.
fn release(slot: u64, end: u64) {
    for page in pages(slot).take_while(|page| *page < end) {
        // SAFETY: mapped by `Stack::new`, and the stack is no longer in use.
        unsafe { paging::unmap_and_free(page) };
    }
    SLOTS.lock().free.push(slot);
}

impl Drop for Stack {
    fn drop(&mut self) {
        release(self.slot, self.top());
    }
}
