//! Memory that several programs can map at once.

use crate::claim::Claim;
use crate::memory;
use crate::paging::{self, DirectMap};
use alloc::vec::Vec;
use core::sync::atomic::{AtomicUsize, Ordering};
use ynot_abi::Error;
use ynot_abi::memory::{MAX_MEMORY, PAGE};
use ynot_kernel_core::frames::{FRAME_SIZE, Frame};
use ynot_x86_paging::TableMemory;

const _: () = assert!(PAGE as u64 == FRAME_SIZE);

/// 1 GiB. It also bounds the heap that the lists of frames need.
const MAX_TOTAL: usize = (1 << 30) / PAGE;

/// 16 MiB, so that programs can still start on a machine with little memory.
const FOR_PROGRAMS: usize = (16 << 20) / PAGE;

/// Frames in all shared memory. Grows only under a [`Claim`].
static TOTAL: AtomicUsize = AtomicUsize::new(0);

/// Released once nothing refers to it: no handle and no mapping.
pub struct SharedMemory {
    frames: Vec<u64>,
}

impl SharedMemory {
    /// Zeroed memory for so many bytes, rounded up to at least one page.
    pub fn new(bytes: usize) -> Result<Self, Error> {
        if bytes > MAX_MEMORY {
            return Err(Error::TooLong);
        }
        let count = bytes.div_ceil(PAGE).max(1);
        let claim = Claim::begin();
        claim.check(count + FOR_PROGRAMS)?;
        let limit = MAX_TOTAL.min(memory::stats().managed / 2);
        if TOTAL.load(Ordering::Relaxed) + count > limit {
            return Err(Error::OutOfMemory);
        }
        let mut memory = Self { frames: Vec::new() };
        let reserved = memory.frames.try_reserve_exact(count);
        reserved.map_err(|_| Error::OutOfMemory)?;
        for _ in 0..count {
            // On failure, dropping `memory` returns the others.
            let frame = DirectMap.allocate().ok_or(Error::OutOfMemory)?;
            memory.frames.push(frame);
            TOTAL.fetch_add(1, Ordering::Relaxed);
        }
        Ok(memory)
    }

    /// In bytes.
    pub fn len(&self) -> usize {
        self.frames.len() * PAGE
    }

    /// Copies from `offset` on. The range must be inside. Programs can change
    /// the contents at any time, so read each part only once.
    pub fn read(&self, mut offset: usize, mut target: &mut [u8]) {
        assert!(offset <= self.len() && target.len() <= self.len() - offset);
        while !target.is_empty() {
            let at = offset % PAGE;
            let (part, rest) = target.split_at_mut((PAGE - at).min(target.len()));
            let source = paging::direct(self.frames[offset / PAGE]).wrapping_add(at);
            // SAFETY: the part lies in one page, which this owns, and `part` is
            // kernel memory of the same length.
            unsafe {
                part.as_mut_ptr()
                    .copy_from_nonoverlapping(source, part.len())
            };
            offset += part.len();
            target = rest;
        }
    }

    /// The physical address of each page.
    pub fn frames(&self) -> &[u64] {
        &self.frames
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        for address in &self.frames {
            let freed = Frame::from_address(*address).map(memory::free_frame);
            assert_eq!(freed, Some(Ok(())), "releasing shared memory {address:#x}");
        }
        TOTAL.fetch_sub(self.frames.len(), Ordering::Relaxed);
    }
}
