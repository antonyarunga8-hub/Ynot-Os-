//! Safe access to memory that is shared with other programs.
//!
//! Another program can change it at any moment. So it is read and written word
//! by word, and there is no way to get an ordinary reference to it. Copy what
//! you check before you check it.

use crate::{Handle, checked};
use core::slice;
use core::sync::atomic::{AtomicU32, Ordering};
use ynot_abi::Error;
use ynot_abi::call;
use ynot_abi::memory::{Mapping, PAGE, region_address};

/// Shared memory that this program has mapped, until dropped.
pub struct SharedMemory {
    address: u64,
    count: usize,
    writable: bool,
}

/// Creates shared memory for at least so many 32-bit words, all zero. Whoever
/// gets the handle can read and write it.
pub fn create(words: usize) -> Result<(Handle, SharedMemory), Error> {
    let bytes = words.checked_mul(4).ok_or(Error::TooLong)?;
    let handle = Handle(checked(call::MEMORY, [bytes as u64, 0, 0, 0])? as u32);
    match open(handle) {
        Ok(memory) => Ok((handle, memory)),
        Err(error) => {
            crate::close(handle)?;
            Err(error)
        }
    }
}

/// Another handle to the same memory, which allows only reading.
pub fn read_only(memory: Handle) -> Result<Handle, Error> {
    let handle = checked(call::VIEW, [memory.0 as u64, 0, 0, 0])?;
    Ok(Handle(handle as u32))
}

/// Maps the memory that a handle refers to. The handle can be closed or given
/// away afterwards.
pub fn open(memory: Handle) -> Result<SharedMemory, Error> {
    let mapping = Mapping::decode(checked(call::MAP, [memory.0 as u64, 0, 0, 0])?);
    Ok(SharedMemory {
        address: region_address(mapping.region),
        count: mapping.pages * PAGE / 4,
        writable: mapping.writable,
    })
}

impl SharedMemory {
    fn words(&self) -> &[AtomicU32] {
        // SAFETY: the kernel mapped so many words here, and they stay until this
        // is dropped. Atomics may change at any time. If the memory is not
        // writable, `writable_words` keeps anyone from storing to them.
        unsafe { slice::from_raw_parts(self.address as *const AtomicU32, self.count) }
    }

    fn writable_words(&self) -> &[AtomicU32] {
        assert!(self.writable, "this shared memory is read-only");
        self.words()
    }

    /// In words. As the kernel says, so it can be relied on.
    pub fn len(&self) -> usize {
        self.count
    }

    /// Never, but expected next to `len`.
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn is_writable(&self) -> bool {
        self.writable
    }

    pub fn address(&self) -> u64 {
        self.address
    }

    /// Panics if `index` is out of range, as the functions below do.
    pub fn get(&self, index: usize) -> u32 {
        self.words()[index].load(Ordering::Acquire)
    }

    /// Panics if the memory is read-only, as the functions below do.
    pub fn set(&self, index: usize, value: u32) {
        self.writable_words()[index].store(value, Ordering::Release);
    }

    pub fn read(&self, start: usize, target: &mut [u32]) {
        let source = &self.words()[start..][..target.len()];
        for (target, source) in target.iter_mut().zip(source) {
            *target = source.load(Ordering::Relaxed);
        }
    }

    pub fn write(&self, start: usize, source: &[u32]) {
        let target = &self.writable_words()[start..][..source.len()];
        for (target, source) in target.iter().zip(source) {
            target.store(*source, Ordering::Relaxed);
        }
    }

    pub fn fill(&self, start: usize, count: usize, value: u32) {
        for word in &self.writable_words()[start..][..count] {
            word.store(value, Ordering::Relaxed);
        }
    }
}

impl Drop for SharedMemory {
    fn drop(&mut self) {
        // Cannot fail, because only this unmaps it.
        let _ = checked(call::UNMAP, [self.address, 0, 0, 0]);
    }
}
