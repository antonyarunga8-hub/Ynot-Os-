//! The memory of one program.
//!
//! The kernel never follows a program's pointers. It looks each page up in the
//! program's own tables, checks it, and copies through the direct map.

use crate::claim::Claim;
use crate::paging::DirectMap;
use crate::shared_memory::SharedMemory;
use crate::sync::KernelLock;
use crate::{cpu, memory, paging};
use alloc::sync::Arc;
use ynot_abi::Error;
use ynot_abi::memory::{MAX_REGIONS, region_address};
use ynot_kernel_core::frames::Frame;
use ynot_x86_paging::{Access, MapError, Mapper, PAGE_SIZE, TableMemory};

/// End of the lower half, all of which belongs to the program.
const LOWER_HALF_END: u64 = 1 << 47;

#[derive(Debug, PartialEq, Eq)]
pub struct BadAddress;

pub struct UserSpace {
    mapper: Mapper<DirectMap>,
    /// Keeps shared memory alive while it is mapped.
    regions: KernelLock<[Option<Arc<SharedMemory>>; MAX_REGIONS]>,
}

/// More than the page tables that one region can need: eight for its pages, and
/// one for each level above.
const REGION_TABLES: usize = 16;

/// The address of each page of shared memory in a region.
fn region_pages(region: usize, memory: &SharedMemory) -> impl Iterator<Item = u64> {
    let start = region_address(region);
    (0..memory.frames().len() as u64).map(move |index| start + index * PAGE_SIZE)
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
        paging::new_user_mapper().map(|mapper| Self {
            mapper,
            regions: KernelLock::new([const { None }; MAX_REGIONS]),
        })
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

    /// Maps shared memory and returns its region. Only the program's own thread
    /// may call this, so nothing else looks at the tables meanwhile.
    pub fn map_shared(&self, memory: Arc<SharedMemory>, writable: bool) -> Result<usize, Error> {
        let free = self.regions.lock().iter().position(Option::is_none);
        let region = free.ok_or(Error::LimitReached)?;
        let access = Access {
            writable,
            ..Access::READ_ONLY
        };
        let mut mapper = Mapper::new(self.root(), DirectMap);
        let claim = Claim::begin();
        claim.check(REGION_TABLES)?;
        for (page, frame) in region_pages(region, &memory).zip(memory.frames()) {
            // The region was empty, and the tables were just accounted for.
            let mapped = mapper.map(page, *frame, access);
            assert_eq!(mapped, Ok(()), "mapping shared memory at {page:#x}");
        }
        drop(claim);
        self.regions.lock()[region] = Some(memory);
        Ok(region)
    }

    /// As for [`Self::map_shared`], only the program's own thread may call this.
    /// Its address space must be the current one.
    pub fn unmap_shared(&self, region: usize) -> Result<(), BadAddress> {
        let memory = self.regions.lock()[region].take().ok_or(BadAddress)?;
        remove_pages(&mut Mapper::new(self.root(), DirectMap), region, &memory);
        // Only now may the frames be used for something else.
        drop(memory);
        Ok(())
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

fn remove_pages(mapper: &mut Mapper<DirectMap>, region: usize, memory: &SharedMemory) {
    for page in region_pages(region, memory) {
        let removed = mapper.unmap(page);
        assert!(removed.is_ok(), "shared memory was not at {page:#x}");
        cpu::flush_page(page);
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
        // Others may still use shared memory, so it must not be released with the
        // pages that belong to this program alone.
        let regions = core::mem::replace(&mut *self.regions.lock(), [const { None }; MAX_REGIONS]);
        for (region, memory) in regions.iter().enumerate() {
            if let Some(memory) = memory {
                remove_pages(&mut self.mapper, region, memory);
            }
        }
        self.mapper.release_lower_half(free);
        free(root);
    }
}
