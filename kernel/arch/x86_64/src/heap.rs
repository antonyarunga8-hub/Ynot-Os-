//! The kernel's global allocator.

use crate::sync::KernelLock;
use crate::{memory, paging};
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};
use core::ptr;
use ynot_kernel_core::frames::FRAME_SIZE;
use ynot_kernel_core::heap::{Heap, HeapError, HeapStats};
use ynot_x86_paging::Access;

pub const BASE: u64 = 0xFFFF_D000_0000_0000;
const LIMIT: usize = 64 << 20;
/// Growing in larger steps keeps page-table work rare.
const MIN_GROWTH: usize = 256 << 10;

/// Interrupt handlers must not allocate: the interrupted code may hold the lock.
struct KernelHeap(KernelLock<Heap>);

#[global_allocator]
static HEAP: KernelHeap = KernelHeap(KernelLock::new(Heap::new(BASE as usize)));

/// Maps enough new pages for `layout`. Returns `false`, having changed nothing,
/// if the limit or physical memory is reached.
fn grow(heap: &mut Heap, layout: Layout) -> bool {
    let page = FRAME_SIZE as usize;
    let used = heap.end() - BASE as usize;
    let wanted = layout
        .size()
        .checked_add(layout.align())
        .and_then(|bytes| bytes.max(MIN_GROWTH).checked_next_multiple_of(page));
    let Some(bytes) = wanted.filter(|bytes| *bytes <= LIMIT - used) else {
        return false;
    };
    let start = heap.end() as u64;
    let end = start + bytes as u64;
    for virt in (start..end).step_by(page) {
        let mapped = memory::allocate_frame().is_some_and(|frame| {
            // SAFETY: the frame is ours, and the range belongs to the heap.
            let result = unsafe { paging::map(virt, frame.address(), Access::READ_WRITE) };
            result.is_ok() || {
                memory::free_frame(frame).expect("frame was just allocated");
                false
            }
        });
        if !mapped {
            for undo in (start..virt).step_by(page) {
                // SAFETY: mapped by this loop and not yet given to the heap.
                unsafe { paging::unmap_and_free(undo) };
            }
            return false;
        }
    }
    // SAFETY: the pages were just mapped and are used by nothing else.
    unsafe { heap.grow(bytes) }.unwrap_or_else(|error| panic!("kernel heap: {error:?}"));
    true
}

// SAFETY: blocks come from `Heap`, which never hands out overlapping memory
// and honours the requested size and alignment.
unsafe impl GlobalAlloc for KernelHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let mut heap = self.0.lock();
        loop {
            match heap.allocate(layout) {
                Ok(block) => return block,
                Err(HeapError::OutOfMemory) if grow(&mut heap, layout) => {}
                Err(HeapError::OutOfMemory) => return ptr::null_mut(),
                // Continuing would spread the damage.
                Err(error) => panic!("kernel heap: {error:?}"),
            }
        }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        // SAFETY: guaranteed by the caller.
        if let Err(error) = unsafe { self.0.lock().free(block, layout) } {
            panic!("kernel heap: {error:?} at {block:p}");
        }
    }
}

/// How many frames the heap may still take before it reaches its limit.
pub fn frames_to_limit() -> usize {
    let used = HEAP.0.lock().end() - BASE as usize;
    (LIMIT - used) / FRAME_SIZE as usize
}

pub fn verify() -> Result<HeapStats, HeapError> {
    HEAP.0.lock().verify()
}

/// Exercises the heap through the standard collections, including growth and a
/// request that must fail.
pub fn self_test() -> Result<HeapStats, &'static str> {
    let used = || verify().map(|s| s.used).map_err(|_| "heap is corrupted");
    let before = used()?;
    {
        let boxed = Box::new(0xA5A5_5A5Au32);
        let mut map = BTreeMap::new();
        for i in 0..2_000u64 {
            map.insert(i.wrapping_mul(0x9E37_79B9) % 65_537, i);
        }
        // Larger than the first growth step.
        let large: Vec<u64> = (0..100_000).collect();
        let intact = *boxed == 0xA5A5_5A5A
            && map
                .iter()
                .all(|(k, v)| v.wrapping_mul(0x9E37_79B9) % 65_537 == *k)
            && large.iter().enumerate().all(|(i, v)| i as u64 == *v);
        if !intact {
            return Err("contents changed");
        }
        if Vec::<u8>::new().try_reserve_exact(LIMIT + 1).is_ok() {
            return Err("the size limit was not enforced");
        }
    }
    if used()? != before {
        return Err("memory leaked");
    }
    verify().map_err(|_| "heap is corrupted")
}
