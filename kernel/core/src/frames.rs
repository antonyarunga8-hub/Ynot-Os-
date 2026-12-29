//! Physical frame allocator.
//!
//! Two bitmaps cover every frame below the highest usable address:
//! * `managed`: the frame is RAM the allocator owns. Fixed after boot.
//! * `used`: the frame is not available. Always set for unmanaged frames.
//!
//! Keeping both lets [`FrameAllocator::free`] reject a double free, and a free
//! of memory the allocator never owned, instead of corrupting its state.

pub const FRAME_SIZE: u64 = 4096;
const BITS: usize = u64::BITS as usize;

/// A 4 KiB physical frame, identified by its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Frame(usize);

impl Frame {
    pub fn address(self) -> u64 {
        self.0 as u64 * FRAME_SIZE
    }

    /// `None` unless `address` is frame aligned.
    pub fn from_address(address: u64) -> Option<Self> {
        address
            .is_multiple_of(FRAME_SIZE)
            .then_some(Self((address / FRAME_SIZE) as usize))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeError {
    NotManaged,
    AlreadyFree,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    pub managed: usize,
    pub free: usize,
}

pub struct FrameAllocator<'a> {
    managed: &'a mut [u64],
    used: &'a mut [u64],
    frames: usize,
    stats: Stats,
    /// Word index below which no frame is free.
    hint: usize,
}

impl<'a> FrameAllocator<'a> {
    /// Words of storage needed to track `frames` frames.
    pub const fn storage_words(frames: usize) -> usize {
        2 * frames.div_ceil(BITS)
    }

    /// Creates an allocator that owns nothing yet.
    ///
    /// Panics if `storage` is shorter than [`Self::storage_words`].
    pub fn new(storage: &'a mut [u64], frames: usize) -> Self {
        let words = frames.div_ceil(BITS);
        let (managed, rest) = storage.split_at_mut(words);
        let used = &mut rest[..words];
        managed.fill(0);
        used.fill(u64::MAX);
        Self {
            managed,
            used,
            frames,
            stats: Stats {
                managed: 0,
                free: 0,
            },
            hint: words,
        }
    }

    /// Hands every whole frame inside `[start, end)` to the allocator.
    /// Frames already managed are left alone, so overlaps are harmless.
    pub fn add_range(&mut self, start: u64, end: u64) {
        let first = start.div_ceil(FRAME_SIZE) as usize;
        let last = ((end / FRAME_SIZE) as usize).min(self.frames);
        for frame in first..last {
            let (word, mask) = (frame / BITS, 1 << (frame % BITS));
            if self.managed[word] & mask == 0 {
                self.managed[word] |= mask;
                self.used[word] &= !mask;
                self.stats.managed += 1;
                self.stats.free += 1;
                self.hint = self.hint.min(word);
            }
        }
    }

    /// Takes the lowest free frame. Its contents are unspecified.
    pub fn allocate(&mut self) -> Option<Frame> {
        let offset = self.used[self.hint..].iter().position(|w| *w != u64::MAX);
        let Some(word) = offset.map(|o| o + self.hint) else {
            self.hint = self.used.len();
            return None;
        };
        let bit = self.used[word].trailing_ones() as usize;
        self.used[word] |= 1 << bit;
        self.hint = word;
        self.stats.free -= 1;
        Some(Frame(word * BITS + bit))
    }

    pub fn free(&mut self, frame: Frame) -> Result<(), FreeError> {
        let (word, mask) = (frame.0 / BITS, 1u64 << (frame.0 % BITS));
        if self.managed.get(word).is_none_or(|w| w & mask == 0) {
            return Err(FreeError::NotManaged);
        }
        if self.used[word] & mask == 0 {
            return Err(FreeError::AlreadyFree);
        }
        self.used[word] &= !mask;
        self.hint = self.hint.min(word);
        self.stats.free += 1;
        Ok(())
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn storage(frames: usize) -> Vec<u64> {
        vec![0xAAAA; FrameAllocator::storage_words(frames)]
    }

    #[test]
    fn partial_frames_are_never_handed_out() {
        let mut s = storage(100);
        let mut a = FrameAllocator::new(&mut s, 100);
        a.add_range(0x1001, 0x4FFF);
        assert_eq!(
            a.stats(),
            Stats {
                managed: 2,
                free: 2
            }
        );
        assert_eq!(a.allocate().unwrap().address(), 0x2000);
        assert_eq!(a.allocate().unwrap().address(), 0x3000);
        assert_eq!(a.allocate(), None);
        a.add_range(0x9000, 0x9800);
        assert_eq!(a.allocate(), None);
    }

    #[test]
    fn ranges_are_clipped_and_overlap_safely() {
        let mut s = storage(70);
        let mut a = FrameAllocator::new(&mut s, 70);
        a.add_range(68 * FRAME_SIZE, u64::MAX);
        a.add_range(67 * FRAME_SIZE, 69 * FRAME_SIZE);
        assert_eq!(
            a.stats(),
            Stats {
                managed: 3,
                free: 3
            }
        );
    }

    #[test]
    fn bad_frees_are_rejected_without_side_effects() {
        let mut s = storage(64);
        let mut a = FrameAllocator::new(&mut s, 64);
        a.add_range(0x1000, 0x3000);
        let frame = a.allocate().unwrap();
        assert_eq!(a.free(Frame(40)), Err(FreeError::NotManaged));
        assert_eq!(a.free(Frame(1 << 40)), Err(FreeError::NotManaged));
        assert_eq!(a.free(frame), Ok(()));
        assert_eq!(a.free(frame), Err(FreeError::AlreadyFree));
        assert_eq!(
            a.stats(),
            Stats {
                managed: 2,
                free: 2
            }
        );
    }

    #[test]
    fn unaligned_addresses_are_not_frames() {
        assert_eq!(Frame::from_address(0x1001), None);
        assert_eq!(Frame::from_address(0x3000).unwrap().address(), 0x3000);
    }

    #[test]
    fn random_operations_match_a_model() {
        const FRAMES: usize = 1000;
        let mut s = storage(FRAMES);
        let mut a = FrameAllocator::new(&mut s, FRAMES);
        a.add_range(10 * FRAME_SIZE, 300 * FRAME_SIZE);
        a.add_range(500 * FRAME_SIZE, 900 * FRAME_SIZE);
        let mut free: BTreeSet<usize> = (10..300).chain(500..900).collect();
        let mut held: Vec<Frame> = Vec::new();
        let mut state = 0x2545_F491_4F6C_DD1Du64;

        for step in 0..100_000u64 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // Alternate between mostly allocating and mostly freeing, so that
            // both exhaustion and an empty state are reached.
            let bias = if (step / 2_000).is_multiple_of(2) {
                3
            } else {
                1
            };
            if state % 4 < bias {
                let got = a.allocate();
                assert_eq!(got.map(|f| f.0), free.pop_first());
                held.extend(got);
            } else if !held.is_empty() {
                let frame = held.swap_remove((state >> 32) as usize % held.len());
                assert_eq!(a.free(frame), Ok(()));
                assert!(free.insert(frame.0));
            }
            assert_eq!(
                a.stats(),
                Stats {
                    managed: 690,
                    free: free.len()
                }
            );
        }
    }
}
