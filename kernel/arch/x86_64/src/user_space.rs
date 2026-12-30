//! The memory of one program.
//!
//! The kernel never follows a program's pointers. It looks each page up in the
//! program's own tables, checks it, and copies through the direct map.

use crate::paging::DirectMap;
use crate::{cpu, memory, paging};
use ynot_kernel_core::frames::Frame;
use ynot_x86_paging::{Access, MapError, Mapper, PAGE_SIZE, TableMemory};

/// End of the lower half, all of which belongs to the program.
const LOWER_HALF_END: u64 = 1 << 47;

#[derive(Debug, PartialEq, Eq)]
pub struct BadAddress;

pub struct UserSpace {
    mapper: Mapper<DirectMap>,
}

/// Splits a range at page boundaries. Yields (address, offset, length).
fn pieces(address: u64, length: usize) -> impl Iterator<Item = (u64, usize, usize)> {
    let mut offset = 0;
    core::iter::from_fn(move || {
        let left = length - offset;
        let at = address + offset as u64;
        let size = left.min((PAGE_SIZE - at % PAGE_SIZE) as usize);
        let piece = (at, offset, size);
        offset += size;
        (size > 0).then_some(piece)
    })
}

/// The program's tables map the kernel too, so this check is what keeps a
/// program from passing the address of kernel memory.
fn check_range(address: u64, length: usize) -> Result<(), BadAddress> {
    match address.checked_add(length as u64) {
        Some(end) if end <= LOWER_HALF_END => Ok(()),
        _ => Err(BadAddress),
    }
}

impl UserSpace {
    pub fn new() -> Result<Self, MapError> {
        paging::new_user_mapper().map(|mapper| Self { mapper })
    }

    pub fn root(&self) -> u64 {
        self.mapper.root()
    }

    /// Maps a zeroed page and fills its beginning with `contents`.
    pub fn add_page(
        &mut self,
        address: u64,
        contents: &[u8],
        access: Access,
    ) -> Result<(), MapError> {
        assert!(address < LOWER_HALF_END && contents.len() <= PAGE_SIZE as usize);
        let frame = DirectMap.allocate().ok_or(MapError::OutOfMemory)?;
        // SAFETY: the frame was just allocated, the direct map covers it, and
        // the length was checked.
        unsafe {
            paging::direct(frame).copy_from_nonoverlapping(contents.as_ptr(), contents.len());
        }
        self.mapper
            .map(address, frame, access)
            .inspect_err(|_| free(frame))
    }

    /// The direct-map address of a program address.
    fn locate(&self, address: u64, write: bool) -> Result<*mut u8, BadAddress> {
        let (physical, access) = self.mapper.translate(address).ok_or(BadAddress)?;
        if write && !access.writable {
            return Err(BadAddress);
        }
        Ok(paging::direct(physical))
    }

    pub fn read(&self, address: u64, buffer: &mut [u8]) -> Result<(), BadAddress> {
        check_range(address, buffer.len())?;
        for (at, offset, size) in pieces(address, buffer.len()) {
            let source = self.locate(at, false)?;
            let target = &mut buffer[offset..offset + size];
            // SAFETY: the piece lies in one page that belongs to this program,
            // and `target` is kernel memory of the same length.
            unsafe { target.as_mut_ptr().copy_from_nonoverlapping(source, size) };
        }
        Ok(())
    }

    pub fn write(&self, address: u64, data: &[u8]) -> Result<(), BadAddress> {
        self.check_writable(address, data.len())?;
        for (at, offset, size) in pieces(address, data.len()) {
            let target = self.locate(at, true)?;
            let source = &data[offset..offset + size];
            // SAFETY: as for `read`, and the program may write this page.
            unsafe { target.copy_from_nonoverlapping(source.as_ptr(), size) };
        }
        Ok(())
    }

    pub fn check_writable(&self, address: u64, length: usize) -> Result<(), BadAddress> {
        check_range(address, length)?;
        pieces(address, length).try_for_each(|(at, ..)| self.locate(at, true).map(drop))
    }
}

fn free(address: u64) {
    let freed = Frame::from_address(address).map(memory::free_frame);
    assert_eq!(freed, Some(Ok(())), "releasing program memory {address:#x}");
}

impl Drop for UserSpace {
    fn drop(&mut self) {
        let root = self.mapper.root();
        assert!(cpu::read_cr3() != root, "address space still in use");
        self.mapper.release_lower_half(free);
        free(root);
    }
}
