//! Early memory management: address-space cleanup and physical frames.

use crate::cpu;
use core::fmt;
use ynot_boot_protocol::{BootInfo, MemoryKind, MemoryRegion};
use ynot_kernel_core::frames::{FRAME_SIZE, Frame, FrameAllocator, FreeError, Stats};
use ynot_kernel_core::sync::SpinLock;

/// Memory below this is left alone: firmware commonly uses it without saying
/// so, and starting other processors will need some of it.
const LOW_MEMORY_END: u64 = 1 << 20;

static FRAMES: SpinLock<Option<FrameAllocator<'static>>> = SpinLock::new(None);

#[derive(Debug)]
pub enum MemoryError {
    NoUsableMemory,
    NoRoomForBitmap,
    SelfTest(&'static str),
}

impl fmt::Display for MemoryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoUsableMemory => f.write_str("no usable memory reported"),
            Self::NoRoomForBitmap => f.write_str("no region can hold the frame bitmap"),
            Self::SelfTest(what) => write!(f, "self-test failed: {what}"),
        }
    }
}

pub struct Summary {
    pub stats: Stats,
    /// End of the highest usable region.
    pub top: u64,
}

pub fn allocate_frame() -> Option<Frame> {
    FRAMES.lock().as_mut()?.allocate()
}

pub fn free_frame(frame: Frame) -> Result<(), FreeError> {
    match FRAMES.lock().as_mut() {
        Some(allocator) => allocator.free(frame),
        None => Err(FreeError::NotManaged),
    }
}

pub fn stats() -> Stats {
    let empty = Stats {
        managed: 0,
        free: 0,
    };
    FRAMES.lock().as_ref().map_or(empty, FrameAllocator::stats)
}

/// Gives the allocator the memory that held the loader, the kernel file and the
/// hand-off data. Returns the number of frames gained.
///
/// # Safety
/// `info` and `regions` must be copies of the loader's data. The page tables
/// must have been relocated, and nothing may refer to loader memory any more.
pub unsafe fn reclaim_loader(info: &BootInfo, regions: &[MemoryRegion]) -> usize {
    let mut guard = FRAMES.lock();
    let Some(allocator) = guard.as_mut() else {
        return 0;
    };
    let before = allocator.stats().managed;
    let kernel = info.kernel_phys_base..info.kernel_phys_base + info.kernel_phys_size;
    for region in regions.iter().filter(|r| r.kind == MemoryKind::LOADER) {
        let start = region.start.max(LOW_MEMORY_END);
        let end = region.end().min(info.direct_map_size);
        // Everything before the kernel image, then everything after it.
        allocator.add_range(start, end.min(kernel.start));
        allocator.add_range(start.max(kernel.end), end);
    }
    allocator.stats().managed - before
}

/// Unmaps the lower half of the address space, which the loader needed only to
/// switch page tables. After this, null-pointer accesses fault.
///
/// # Safety
/// `info` must come from the loader, and nothing may still use a lower-half
/// address.
pub unsafe fn drop_identity_map(info: &BootInfo) {
    let root = cpu::read_cr3();
    let entry = (info.direct_map_base + (root & !0xFFF)) as *mut u64;
    // SAFETY: CR3 holds the physical address of the live top-level table, which
    // the direct map covers. Rewriting CR3 flushes the stale translations.
    unsafe {
        entry.write_volatile(0);
        cpu::write_cr3(root);
    }
}

/// Gives all usable memory to the frame allocator.
///
/// # Safety
/// `info` and `regions` must come from the loader; must be called once.
pub unsafe fn init(info: &BootInfo, regions: &[MemoryRegion]) -> Result<Summary, MemoryError> {
    let usable = || {
        regions
            .iter()
            .filter(|r| r.kind == MemoryKind::USABLE)
            .map(|r| {
                let start = r.start.max(LOW_MEMORY_END).next_multiple_of(FRAME_SIZE);
                (start, r.end().min(info.direct_map_size))
            })
            .filter(|(start, end)| start < end)
    };
    let top = usable()
        .map(|(_, end)| end)
        .max()
        .ok_or(MemoryError::NoUsableMemory)?;
    // Loader memory is added later, so it must fit in the bitmaps too.
    let loader = regions.iter().filter(|r| r.kind == MemoryKind::LOADER);
    let tracked = loader.map(|r| r.end().min(info.direct_map_size)).max();
    let frames = (top.max(tracked.unwrap_or(0)) / FRAME_SIZE) as usize;
    let words = FrameAllocator::storage_words(frames);
    let bytes = (words * size_of::<u64>()) as u64;
    let (home, _) = usable()
        .find(|(start, end)| end - start >= bytes)
        .ok_or(MemoryError::NoRoomForBitmap)?;

    // SAFETY: the range is usable RAM inside the direct map, frame aligned, and
    // is excluded from the allocator below, so nothing else will refer to it.
    // Zeroing it first makes it valid as `u64`s.
    let storage = unsafe {
        let base = (info.direct_map_base + home) as *mut u64;
        base.write_bytes(0, words);
        core::slice::from_raw_parts_mut(base, words)
    };
    let mut allocator = FrameAllocator::new(storage, frames);
    for (start, end) in usable() {
        let start = if start == home { start + bytes } else { start };
        allocator.add_range(start, end);
    }
    let stats = allocator.stats();
    *FRAMES.lock() = Some(allocator);
    Ok(Summary { stats, top })
}

/// Allocates frames, checks through the direct map that each is distinct
/// working memory, and returns them all. Also checks the highest usable frame,
/// which proves that the direct map reaches the end of RAM.
///
/// # Safety
/// `info` must come from the loader, and [`init`] must have succeeded.
pub unsafe fn self_test(info: &BootInfo, top: u64) -> Result<usize, MemoryError> {
    const COUNT: usize = 256;
    let fail = |what| Err(MemoryError::SelfTest(what));
    let mut guard = FRAMES.lock();
    let allocator = guard.as_mut().ok_or(MemoryError::NoUsableMemory)?;
    let before = allocator.stats();

    let mut taken: [Option<Frame>; COUNT] = [None; COUNT];
    for slot in &mut taken {
        *slot = allocator.allocate();
        if slot.is_none() {
            return fail("out of frames");
        }
    }
    let words = |frame: Frame| {
        let base = (info.direct_map_base + frame.address()) as *mut u64;
        (0..FRAME_SIZE as usize / 8).map(move |i| base.wrapping_add(i))
    };
    // Each word gets a value derived from its own address, so two frames that
    // alias the same memory cannot both verify.
    let pattern = |word: *mut u64| (word as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    // Refusing to free it again shows that the allocator owns the frame and that
    // nothing is using it. The lock is held, so that stays true.
    let highest = Frame::from_address(top / FRAME_SIZE * FRAME_SIZE - FRAME_SIZE);
    if highest.map(|f| allocator.free(f)) != Some(Err(FreeError::AlreadyFree)) {
        return fail("highest frame is not free");
    }
    let tested = || {
        taken
            .iter()
            .chain([&highest])
            .flatten()
            .flat_map(|f| words(*f))
    };
    for word in tested() {
        // SAFETY: the allocator gave us this frame or, for the highest one, is
        // locked and lists it as free. The direct map covers both.
        unsafe { word.write_volatile(pattern(word)) }
    }
    for word in tested() {
        // SAFETY: as above.
        if unsafe { word.read_volatile() } != pattern(word) {
            return fail("memory did not hold its value");
        }
    }
    for frame in taken.into_iter().flatten() {
        if allocator.free(frame).is_err() {
            return fail("free was rejected");
        }
    }
    if allocator.stats() != before {
        return fail("frames leaked");
    }
    Ok(COUNT + 1)
}
