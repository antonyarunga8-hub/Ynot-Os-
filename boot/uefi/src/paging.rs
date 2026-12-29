//! Builds the four-level page tables the kernel starts on.

use crate::{BootError, Firmware};
use ynot_boot_protocol::{DIRECT_MAP_BASE, DIRECT_MAP_LIMIT, PAGE_SIZE};

const PRESENT: u64 = 1;
const WRITABLE: u64 = 1 << 1;
const LARGE: u64 = 1 << 7;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;
const LARGE_PAGE: u64 = 2 << 20;

type Table = [u64; 512];

pub struct PageTables<'f> {
    firmware: &'f Firmware,
    root: u64,
    /// Third-level table shared by the direct map and the identity map.
    low_memory: u64,
}

fn index(address: u64, level: u32) -> usize {
    (address >> (12 + 9 * level)) as usize & 511
}

impl<'f> PageTables<'f> {
    pub fn new(firmware: &'f Firmware) -> Result<Self, BootError> {
        let mut tables = Self {
            firmware,
            root: firmware.allocate_zeroed(1)?,
            low_memory: firmware.allocate_zeroed(1)?,
        };
        let shared = tables.low_memory | PRESENT | WRITABLE;
        let root = tables.root;
        tables.table(root)[index(DIRECT_MAP_BASE, 3)] = shared | NO_EXECUTE;
        // The loader is running from identity-mapped memory when it switches
        // tables. The kernel removes this entry as soon as it is running.
        tables.table(root)[0] = shared;
        Ok(tables)
    }

    pub fn root(&self) -> u64 {
        self.root
    }

    fn table(&mut self, phys: u64) -> &mut Table {
        // SAFETY: every address passed here came from `allocate_zeroed(1)`, so
        // it is a page-aligned, initialised page owned by `self`, and firmware
        // identity-maps memory while boot services are running.
        unsafe { &mut *(phys as *mut Table) }
    }

    fn descend(&mut self, table: u64, index: usize) -> Result<u64, BootError> {
        let entry = self.table(table)[index];
        if entry & PRESENT != 0 {
            return Ok(entry & ADDRESS);
        }
        let next = self.firmware.allocate_zeroed(1)?;
        self.table(table)[index] = next | PRESENT | WRITABLE;
        Ok(next)
    }

    /// Adds `[start, end)`, widened to 2 MiB boundaries, to the direct map.
    pub fn map_low(&mut self, start: u64, end: u64) -> Result<(), BootError> {
        let mut phys = start / LARGE_PAGE * LARGE_PAGE;
        while phys < end.min(DIRECT_MAP_LIMIT) {
            let directory = self.descend(self.low_memory, index(phys, 2))?;
            self.table(directory)[index(phys, 1)] = phys | PRESENT | WRITABLE | LARGE;
            phys += LARGE_PAGE;
        }
        Ok(())
    }

    /// Maps one 4 KiB kernel page.
    pub fn map_kernel_page(
        &mut self,
        virt: u64,
        phys: u64,
        writable: bool,
        executable: bool,
    ) -> Result<(), BootError> {
        debug_assert!(virt.is_multiple_of(PAGE_SIZE) && phys.is_multiple_of(PAGE_SIZE));
        let mut table = self.root;
        for level in [3, 2, 1] {
            table = self.descend(table, index(virt, level))?;
        }
        let mut entry = phys | PRESENT;
        if writable {
            entry |= WRITABLE;
        }
        if !executable {
            entry |= NO_EXECUTE;
        }
        self.table(table)[index(virt, 0)] = entry;
        Ok(())
    }
}
