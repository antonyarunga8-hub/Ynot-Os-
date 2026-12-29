//! Kernel heap: a first-fit allocator over one growable address range.
//!
//! Free blocks form a list sorted by address, stored inside the free memory
//! itself, and adjacent free blocks are always merged. Each list node carries a
//! check word, so a stray write into free memory is reported instead of being
//! followed as a pointer.

use core::alloc::Layout;
use core::ptr;

/// Every block address and size is a multiple of this.
const UNIT: usize = 32;
const CHECK_KEY: usize = 0x594E_4F54_4845_4150;
/// List terminator. Never a valid block address.
const NONE: usize = 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeapError {
    OutOfMemory,
    /// The address or size does not describe a block of this heap.
    InvalidFree,
    /// Some of the block is already free.
    DoubleFree,
    /// A free block was overwritten.
    Corrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeapStats {
    pub size: usize,
    pub used: usize,
    pub free_blocks: usize,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Node {
    size: usize,
    next: usize,
    check: usize,
}

const _: () = assert!(size_of::<Node>() <= UNIT);

pub struct Heap {
    start: usize,
    end: usize,
    first: usize,
    used: usize,
}

fn block_size(layout: Layout) -> Option<usize> {
    layout.size().max(1).checked_next_multiple_of(UNIT)
}

fn check_word(address: usize, size: usize, next: usize) -> usize {
    CHECK_KEY ^ address ^ size.rotate_left(17) ^ next.rotate_left(31)
}

impl Heap {
    /// An empty heap that will occupy addresses from `start`, which must be a
    /// non-zero multiple of 32.
    pub const fn new(start: usize) -> Self {
        assert!(start != NONE && start.is_multiple_of(UNIT));
        Self {
            start,
            end: start,
            first: NONE,
            used: 0,
        }
    }

    pub fn end(&self) -> usize {
        self.end
    }

    /// Extends the heap by `bytes`, rounded down to whole blocks.
    ///
    /// # Safety
    /// The `bytes` bytes after [`Self::end`] must be mapped, writable and used
    /// by nothing else, for as long as the heap exists.
    pub unsafe fn grow(&mut self, bytes: usize) -> Result<(), HeapError> {
        let bytes = bytes / UNIT * UNIT;
        if bytes == 0 {
            return Ok(());
        }
        let address = self.end;
        self.end += bytes;
        // SAFETY: the caller gave this range to the heap.
        unsafe { self.insert(address, bytes) }
    }

    pub fn allocate(&mut self, layout: Layout) -> Result<*mut u8, HeapError> {
        let size = block_size(layout).ok_or(HeapError::OutOfMemory)?;
        let align = layout.align().max(UNIT);
        let (mut previous, mut current) = (NONE, self.first);
        while current != NONE {
            let node = self.read(current)?;
            let block_end = current + node.size;
            let candidate = current.checked_next_multiple_of(align);
            if let Some(address) = candidate
                && let Some(end) = address.checked_add(size)
                && end <= block_end
            {
                let mut next = node.next;
                if end < block_end {
                    self.write(end, block_end - end, next);
                    next = end;
                }
                if address > current {
                    self.write(current, address - current, next);
                    next = current;
                }
                self.link(previous, next)?;
                self.used += size;
                return Ok(ptr::with_exposed_provenance_mut(address));
            }
            (previous, current) = (current, node.next);
        }
        Err(HeapError::OutOfMemory)
    }

    /// # Safety
    /// `pointer` must have come from [`Self::allocate`] with the same `layout`,
    /// and nothing may use the memory afterwards. Misuse is detected where
    /// possible, but not always.
    pub unsafe fn free(&mut self, pointer: *mut u8, layout: Layout) -> Result<(), HeapError> {
        let address = pointer.expose_provenance();
        let size = block_size(layout).ok_or(HeapError::InvalidFree)?;
        let in_range =
            address >= self.start && address.checked_add(size).is_some_and(|end| end <= self.end);
        if !in_range || !address.is_multiple_of(UNIT) {
            return Err(HeapError::InvalidFree);
        }
        // SAFETY: the range is inside the heap, and the caller gives it up.
        unsafe { self.insert(address, size)? };
        self.used = self.used.checked_sub(size).ok_or(HeapError::Corrupted)?;
        Ok(())
    }

    /// Adds a block to the free list, merging it with its neighbours.
    ///
    /// # Safety
    /// The range must lie inside the heap and be unused.
    unsafe fn insert(&mut self, address: usize, size: usize) -> Result<(), HeapError> {
        let (mut previous, mut next) = (NONE, self.first);
        let mut previous_node = None;
        while next != NONE && next < address {
            let node = self.read(next)?;
            previous_node = Some(node);
            (previous, next) = (next, node.next);
        }
        let end = address + size;
        let previous_end = previous_node.map(|n| previous + n.size);
        if previous_end.is_some_and(|e| e > address) || next != NONE && next < end {
            return Err(HeapError::DoubleFree);
        }

        let (mut merged_size, mut after) = (size, next);
        if next == end {
            let node = self.read(next)?;
            merged_size += node.size;
            after = node.next;
        }
        if let Some(node) = previous_node
            && previous_end == Some(address)
        {
            self.write(previous, node.size + merged_size, after);
            return Ok(());
        }
        self.write(address, merged_size, after);
        self.link(previous, address)
    }

    /// Walks the whole free list and checks that it accounts for every byte.
    pub fn verify(&self) -> Result<HeapStats, HeapError> {
        let (mut free, mut free_blocks) = (0, 0);
        let mut current = self.first;
        while current != NONE {
            let node = self.read(current)?;
            free += node.size;
            free_blocks += 1;
            current = node.next;
        }
        let size = self.end - self.start;
        if free + self.used != size {
            return Err(HeapError::Corrupted);
        }
        Ok(HeapStats {
            size,
            used: self.used,
            free_blocks,
        })
    }

    fn link(&mut self, previous: usize, next: usize) -> Result<(), HeapError> {
        if previous == NONE {
            self.first = next;
        } else {
            let node = self.read(previous)?;
            self.write(previous, node.size, next);
        }
        Ok(())
    }

    /// Reads a node, rejecting anything that is not a plausible, intact block.
    fn read(&self, address: usize) -> Result<Node, HeapError> {
        let aligned = address.is_multiple_of(UNIT);
        if !aligned || address < self.start || address >= self.end {
            return Err(HeapError::Corrupted);
        }
        // SAFETY: the address is aligned and inside memory owned by the heap.
        // Any bit pattern is a valid `Node`.
        let node = unsafe { ptr::with_exposed_provenance::<Node>(address).read() };
        let intact = node.check == check_word(address, node.size, node.next)
            && node.size >= UNIT
            && node.size <= self.end - address
            && (node.next == NONE || node.next > address);
        if intact {
            Ok(node)
        } else {
            Err(HeapError::Corrupted)
        }
    }

    fn write(&mut self, address: usize, size: usize, next: usize) {
        debug_assert!(address >= self.start && address + size <= self.end);
        let check = check_word(address, size, next);
        // SAFETY: callers pass only the start of a free block, which is
        // aligned, inside the heap and at least one unit long.
        unsafe {
            ptr::with_exposed_provenance_mut::<Node>(address).write(Node { size, next, check });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A heap over real host memory, page aligned so that alignment tests hold.
    struct Arena {
        memory: *mut u8,
        layout: Layout,
        heap: Heap,
    }

    impl Arena {
        fn new(size: usize) -> Self {
            let layout = Layout::from_size_align(size, 4096).unwrap();
            // SAFETY: the size is not zero.
            let memory = unsafe { std::alloc::alloc(layout) };
            assert!(!memory.is_null());
            let mut heap = Heap::new(memory.expose_provenance());
            // SAFETY: the arena owns `size` bytes from that address.
            unsafe { heap.grow(size).unwrap() };
            Self {
                memory,
                layout,
                heap,
            }
        }

        fn free(&mut self, pointer: *mut u8, layout: Layout) -> Result<(), HeapError> {
            // SAFETY: tests free only arena memory; misuse is what some check.
            unsafe { self.heap.free(pointer, layout) }
        }
    }

    impl Drop for Arena {
        fn drop(&mut self) {
            // SAFETY: allocated in `new` with this layout.
            unsafe { std::alloc::dealloc(self.memory, self.layout) }
        }
    }

    fn layout(size: usize, align: usize) -> Layout {
        Layout::from_size_align(size, align).unwrap()
    }

    #[test]
    fn exhaustion_is_an_error_and_recoverable() {
        let mut a = Arena::new(4096);
        let l = layout(1024, 8);
        let blocks: Vec<_> = (0..4).map(|_| a.heap.allocate(l).unwrap()).collect();
        assert_eq!(a.heap.allocate(layout(1, 1)), Err(HeapError::OutOfMemory));
        for b in blocks {
            a.free(b, l).unwrap();
        }
        let whole = layout(4096, 4096);
        let b = a.heap.allocate(whole).unwrap();
        a.free(b, whole).unwrap();
        let huge = layout(isize::MAX as usize - 4095, 4096);
        assert_eq!(a.heap.allocate(huge), Err(HeapError::OutOfMemory));
    }

    #[test]
    fn growth_extends_the_last_free_block() {
        let mut a = Arena::new(8192);
        let mut heap = Heap::new(a.heap.start);
        // SAFETY: the arena owns both halves; its own heap is not used again.
        unsafe {
            heap.grow(4096).unwrap();
            assert_eq!(heap.allocate(layout(8192, 8)), Err(HeapError::OutOfMemory));
            heap.grow(4096).unwrap();
        }
        assert!(heap.allocate(layout(8192, 8)).is_ok());
        a.heap = heap;
    }

    #[test]
    fn invalid_and_double_frees_are_detected() {
        let mut a = Arena::new(4096);
        let l = layout(64, 8);
        let first = a.heap.allocate(l).unwrap();
        let second = a.heap.allocate(l).unwrap();
        let outside = ptr::without_provenance_mut(64);
        assert_eq!(a.free(outside, l), Err(HeapError::InvalidFree));
        let inside = second.wrapping_add(8);
        assert_eq!(a.free(inside, l), Err(HeapError::InvalidFree));
        a.free(first, l).unwrap();
        assert_eq!(a.free(first, l), Err(HeapError::DoubleFree));
        a.free(second, l).unwrap();
        assert_eq!(a.free(second, l), Err(HeapError::DoubleFree));
        assert_eq!(a.heap.verify().unwrap().used, 0);
    }

    #[test]
    fn writes_to_free_memory_are_detected() {
        let l = layout(64, 8);
        for offset in 0..size_of::<Node>() {
            let mut a = Arena::new(4096);
            let block = a.heap.allocate(l).unwrap();
            let _keep = a.heap.allocate(l).unwrap();
            a.free(block, l).unwrap();
            // SAFETY: inside the arena; the use after free is the point.
            unsafe { *block.add(offset) ^= 0x10 };
            assert_eq!(a.heap.verify(), Err(HeapError::Corrupted), "byte {offset}");
            assert_eq!(a.heap.allocate(l), Err(HeapError::Corrupted));
        }
    }

    #[test]
    fn random_use_never_overlaps_and_always_merges_back() {
        const SIZE: usize = 256 * 1024;
        let mut a = Arena::new(SIZE);
        let mut live: Vec<(*mut u8, Layout, u8)> = Vec::new();
        let mut state = 0xA076_1D64_78BD_642Fu64;
        for step in 0..60_000u64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let bias = if (step / 3_000).is_multiple_of(2) {
                3
            } else {
                1
            };
            if state % 4 < bias {
                let l = layout((state >> 8) as usize % 3000, 1 << ((state >> 32) % 13));
                match a.heap.allocate(l) {
                    Ok(p) => {
                        assert!(p.addr().is_multiple_of(l.align()));
                        let fill = step as u8;
                        // SAFETY: the heap just gave us `l.size()` bytes.
                        unsafe { p.write_bytes(fill, l.size()) };
                        live.push((p, l, fill));
                    }
                    Err(e) => assert_eq!(e, HeapError::OutOfMemory),
                }
            } else if !live.is_empty() {
                let (p, l, fill) = live.swap_remove((state >> 40) as usize % live.len());
                // SAFETY: still allocated. Any overlap would have changed it.
                let intact = unsafe { std::slice::from_raw_parts(p, l.size()) }
                    .iter()
                    .all(|b| *b == fill);
                assert!(intact, "step {step}");
                a.free(p, l).unwrap();
            }
            if step.is_multiple_of(500) {
                a.heap.verify().unwrap();
            }
        }
        for (p, l, _) in live {
            a.free(p, l).unwrap();
        }
        let clean = HeapStats {
            size: SIZE,
            used: 0,
            free_blocks: 1,
        };
        assert_eq!(a.heap.verify(), Ok(clean));
    }
}
