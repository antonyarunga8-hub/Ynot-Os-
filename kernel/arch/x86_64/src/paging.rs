//! The kernel's own address space.
//!
//! Lock order: heap, then address space, then frames.

use crate::sync::KernelLock;
use crate::{cpu, heap, memory, stack};
use core::sync::atomic::{AtomicU64, Ordering};
use ynot_boot_protocol::{BootInfo, DIRECT_MAP_BASE};
use ynot_kernel_core::frames::{FRAME_SIZE, Frame};
use ynot_x86_paging::{Access, ENTRIES, MapError, Mapper, TableMemory};

/// Device registers are mapped from here, uncached.
const DEVICE_BASE: u64 = 0xFFFF_C000_0000_0000;
/// Used only by tests.
pub const SCRATCH: u64 = 0xFFFF_E000_0000_0000;

/// Everything the kernel maps after [`init`] lies in one of these, or in its
/// own image. Every program's top-level table refers to the same tables below,
/// so a mapping added here is present in all of them.
const REGIONS: [u64; 4] = [DEVICE_BASE, heap::BASE, SCRATCH, stack::BASE];

/// Address of the kernel's top-level table, for code that cannot take locks.
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);

pub fn kernel_root() -> u64 {
    KERNEL_ROOT.load(Ordering::Relaxed)
}

/// Where the direct map puts a physical address.
pub fn direct(physical: u64) -> *mut u8 {
    (DIRECT_MAP_BASE + physical) as *mut u8
}

/// Page tables reached through the direct map.
pub struct DirectMap;

impl DirectMap {
    fn entry(&self, table: u64, index: usize) -> *mut u64 {
        assert!(index < ENTRIES);
        direct(table + index as u64 * 8).cast()
    }
}

impl TableMemory for DirectMap {
    fn allocate(&mut self) -> Option<u64> {
        let frame = memory::allocate_frame()?.address();
        // SAFETY: the allocator just gave us this frame, and the direct map
        // covers all allocatable memory.
        unsafe { direct(frame).write_bytes(0, FRAME_SIZE as usize) };
        Some(frame)
    }

    fn read(&self, table: u64, index: usize) -> u64 {
        // SAFETY: the mapper passes only tables of the live hierarchy, which
        // are frames in the direct map; `entry` checks the index.
        unsafe { self.entry(table, index).read_volatile() }
    }

    fn write(&mut self, table: u64, index: usize, entry: u64) {
        // SAFETY: as for `read`. Whether the new mapping is sound is the
        // responsibility of the callers of `map`, `unmap` and `protect`.
        unsafe { self.entry(table, index).write_volatile(entry) }
    }
}

struct AddressSpace {
    mapper: Mapper<DirectMap>,
    direct_map: core::ops::Range<u64>,
    next_device: u64,
}

static SPACE: KernelLock<Option<AddressSpace>> = KernelLock::new(None);

fn with_space<T>(
    work: impl FnOnce(&mut AddressSpace) -> Result<T, MapError>,
) -> Result<T, MapError> {
    work(
        SPACE
            .lock()
            .as_mut()
            .expect("address space not initialised"),
    )
}

/// Moves the page tables out of loader memory, then removes the kernel image
/// from the direct map, where it would otherwise be writable.
///
/// # Safety
/// `info` must come from the loader, the frame allocator must be running, and
/// this must be called once.
pub unsafe fn init(info: &BootInfo) -> Result<(), MapError> {
    assert_eq!(info.direct_map_base, DIRECT_MAP_BASE);
    let mut mapper = Mapper::new(cpu::read_cr3() & !0xFFF, DirectMap);
    mapper.relocate()?;
    for region in REGIONS {
        mapper.prepare(region)?;
    }
    // SAFETY: the copy maps exactly what the original did.
    unsafe { cpu::write_cr3(mapper.root()) };
    KERNEL_ROOT.store(mapper.root(), Ordering::Relaxed);
    *SPACE.lock() = Some(AddressSpace {
        mapper,
        direct_map: info.direct_map_base..info.direct_map_base + info.direct_map_size,
        next_device: DEVICE_BASE,
    });
    let alias = info.direct_map_base + info.kernel_phys_base;
    for offset in (0..info.kernel_phys_size).step_by(FRAME_SIZE as usize) {
        // SAFETY: the kernel refers to its own image only through its
        // link-time addresses.
        unsafe { unmap(alias + offset)? };
    }
    Ok(())
}

/// # Safety
/// Nothing else may own `phys`, and nothing may depend on `virt` being unmapped.
pub unsafe fn map(virt: u64, phys: u64, access: Access) -> Result<(), MapError> {
    // The processor never caches the absence of a mapping, so no flush.
    with_space(|space| {
        assert!(space.mapper.is_prepared(virt), "{virt:#x} is not shared");
        space.mapper.map(virt, phys, access)
    })
}

/// Returns the physical address that was mapped.
///
/// # Safety
/// Nothing may use `virt` afterwards.
pub unsafe fn unmap(virt: u64) -> Result<u64, MapError> {
    with_space(|space| {
        let phys = space.mapper.unmap(virt)?;
        cpu::flush_page(virt);
        Ok(phys)
    })
}

/// # Safety
/// The new access must suit every existing use of the page.
pub unsafe fn protect(virt: u64, access: Access) -> Result<(), MapError> {
    with_space(|space| {
        space.mapper.protect(virt, access)?;
        cpu::flush_page(virt);
        Ok(())
    })
}

/// Tables for a new program: the kernel's upper half and an empty lower half.
/// The caller owns the top-level table and everything in the lower half.
pub fn new_user_mapper() -> Result<Mapper<DirectMap>, MapError> {
    let root = with_space(|space| space.mapper.new_user_root())?;
    Ok(Mapper::new(root, DirectMap))
}

pub fn translate(virt: u64) -> Option<(u64, Access)> {
    SPACE.lock().as_ref()?.mapper.translate(virt)
}

/// Maps one page of device registers, uncached, and removes its cacheable
/// alias from the direct map. Returns the virtual address.
///
/// # Safety
/// `phys` must be a page of device registers that nothing else has mapped.
pub unsafe fn map_device(phys: u64) -> Result<u64, MapError> {
    with_space(|space| {
        let virt = space.next_device;
        space.mapper.map(virt, phys, Access::DEVICE)?;
        // Leaves an unmapped page between devices.
        space.next_device += 2 * FRAME_SIZE;
        let alias = space.direct_map.start + phys;
        if space.direct_map.contains(&alias) {
            space.mapper.unmap(alias)?;
            cpu::flush_page(alias);
        }
        Ok(virt)
    })
}

/// Maps, writes, protects and unmaps a page, checking each step.
pub fn self_test(info: &BootInfo) -> Result<(), &'static str> {
    const VALUE: u64 = 0x0123_4567_89AB_CDEF;
    let frame = memory::allocate_frame().ok_or("out of frames")?;
    let phys = frame.address();
    // SAFETY: the frame and the scratch address belong to this function alone,
    // and each access is made while the page is mapped with suitable rights.
    unsafe {
        map(SCRATCH, phys, Access::READ_WRITE).map_err(|_| "map failed")?;
        (SCRATCH as *mut u64).write_volatile(VALUE);
        if ((info.direct_map_base + phys) as *const u64).read_volatile() != VALUE {
            return Err("the mapping reached the wrong frame");
        }
        protect(SCRATCH, Access::READ_ONLY).map_err(|_| "protect failed")?;
        if translate(SCRATCH) != Some((phys, Access::READ_ONLY)) {
            return Err("protection was not applied");
        }
        if (SCRATCH as *const u64).read_volatile() != VALUE {
            return Err("protection changed the contents");
        }
        if unmap(SCRATCH) != Ok(phys) || translate(SCRATCH).is_some() {
            return Err("unmap failed");
        }
    }
    let kernel = init as *const () as u64;
    let code = translate(kernel).ok_or("kernel code is not mapped")?;
    if code.1.writable || !code.1.executable {
        return Err("kernel code has the wrong access");
    }
    if translate(info.direct_map_base + code.0).is_some() {
        return Err("kernel code is still in the direct map");
    }
    memory::free_frame(frame).map_err(|_| "free was rejected")
}

/// Undoes [`map`] and returns the frame to the allocator.
///
/// # Safety
/// As for [`unmap`]; the page must have been mapped to an allocated frame.
pub unsafe fn unmap_and_free(virt: u64) {
    // SAFETY: guaranteed by the caller.
    let frame = unsafe { unmap(virt) }.ok().and_then(Frame::from_address);
    let freed = frame.map(memory::free_frame);
    assert_eq!(freed, Some(Ok(())), "releasing page {virt:#x}");
}
