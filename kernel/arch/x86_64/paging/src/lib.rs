//! x86-64 four-level page-table manipulation.
//!
//! Tables are reached through [`TableMemory`], so the logic runs unchanged on
//! the host against simulated memory. This crate only edits tables: the caller
//! must flush stale translations after [`Mapper::unmap`] and [`Mapper::protect`].
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

pub const PAGE_SIZE: u64 = 4096;
pub const ENTRIES: usize = 512;
const LARGE_PAGE_SIZE: u64 = PAGE_SIZE * ENTRIES as u64;

const PRESENT: u64 = 1;
const WRITABLE: u64 = 1 << 1;
/// Reachable from user mode, if set at every level.
const USER: u64 = 1 << 2;
/// Write-through and cache-disable together select uncached memory.
const UNCACHED: u64 = 1 << 3 | 1 << 4;
const LARGE: u64 = 1 << 7;
const NO_EXECUTE: u64 = 1 << 63;
const ADDRESS: u64 = 0x000F_FFFF_FFFF_F000;
const TOP_LEVEL: u32 = 3;
/// First top-level entry of the upper half.
const UPPER_HALF: usize = ENTRIES / 2;

/// Access to the physical frames that hold page tables.
pub trait TableMemory {
    /// A zeroed frame that nothing else uses.
    fn allocate(&mut self) -> Option<u64>;
    fn read(&self, table: u64, index: usize) -> u64;
    fn write(&mut self, table: u64, index: usize, entry: u64);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Access {
    pub writable: bool,
    pub executable: bool,
    pub uncached: bool,
}

impl Access {
    pub const READ_ONLY: Self = Self {
        writable: false,
        executable: false,
        uncached: false,
    };
    pub const READ_WRITE: Self = Self {
        writable: true,
        ..Self::READ_ONLY
    };
    pub const DEVICE: Self = Self {
        uncached: true,
        ..Self::READ_WRITE
    };

    fn bits(self) -> u64 {
        let mut bits = PRESENT;
        if self.writable {
            bits |= WRITABLE;
        }
        if self.uncached {
            bits |= UNCACHED;
        }
        if !self.executable {
            bits |= NO_EXECUTE;
        }
        bits
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    /// Not page aligned, not canonical, or beyond the physical address width.
    BadAddress,
    WritableAndExecutable,
    AlreadyMapped,
    NotMapped,
    OutOfMemory,
    /// A 1 GiB page, which the loader and kernel never create.
    UnsupportedPageSize,
}

pub struct Mapper<M> {
    root: u64,
    memory: M,
}

fn index(address: u64, level: u32) -> usize {
    (address >> (12 + 9 * level)) as usize & (ENTRIES - 1)
}

/// The lower half of the address space belongs to programs and the upper half
/// to the kernel. Deriving the permission from the address means that no caller
/// can expose a kernel page by passing the wrong flag.
fn owner(address: u64) -> u64 {
    if address >> 63 == 0 { USER } else { 0 }
}

fn check_virtual(address: u64) -> Result<(), MapError> {
    // Bits 47 to 63 must all be equal.
    let canonical = matches!(address >> 47, 0 | 0x1_FFFF);
    if canonical && address.is_multiple_of(PAGE_SIZE) {
        Ok(())
    } else {
        Err(MapError::BadAddress)
    }
}

fn check_access(access: Access) -> Result<(), MapError> {
    if access.writable && access.executable {
        Err(MapError::WritableAndExecutable)
    } else {
        Ok(())
    }
}

impl<M: TableMemory> Mapper<M> {
    /// Edits the existing hierarchy whose top-level table is at `root`.
    pub fn new(root: u64, memory: M) -> Self {
        Self { root, memory }
    }

    pub fn root(&self) -> u64 {
        self.root
    }

    /// Replaces every table with a copy in newly allocated memory. The pages
    /// they map are not copied. On failure the original stays in use, and the
    /// frames already taken are lost.
    pub fn relocate(&mut self) -> Result<(), MapError> {
        self.root = self.copy_table(self.root, TOP_LEVEL)?;
        Ok(())
    }

    fn copy_table(&mut self, source: u64, level: u32) -> Result<u64, MapError> {
        let target = self.memory.allocate().ok_or(MapError::OutOfMemory)?;
        for i in 0..ENTRIES {
            let mut entry = self.memory.read(source, i);
            if entry & PRESENT == 0 {
                continue;
            }
            if level > 0 && entry & LARGE == 0 {
                entry = entry & !ADDRESS | self.copy_table(entry & ADDRESS, level - 1)?;
            }
            self.memory.write(target, i, entry);
        }
        Ok(target)
    }

    /// Makes sure that the top-level entry covering `virt` exists.
    pub fn prepare(&mut self, virt: u64) -> Result<(), MapError> {
        let i = index(virt, TOP_LEVEL);
        if self.memory.read(self.root, i) & PRESENT == 0 {
            let next = self.memory.allocate().ok_or(MapError::OutOfMemory)?;
            let flags = PRESENT | WRITABLE | owner(virt);
            self.memory.write(self.root, i, next | flags);
        }
        Ok(())
    }

    pub fn is_prepared(&self, virt: u64) -> bool {
        self.memory.read(self.root, index(virt, TOP_LEVEL)) & PRESENT != 0
    }

    /// A new top-level table with an empty lower half and this one's upper
    /// half. Both share the tables below, so later changes show in both, except
    /// for new top-level entries: [`Self::prepare`] those first.
    pub fn new_user_root(&mut self) -> Result<u64, MapError> {
        let root = self.memory.allocate().ok_or(MapError::OutOfMemory)?;
        for i in UPPER_HALF..ENTRIES {
            let entry = self.memory.read(self.root, i);
            self.memory.write(root, i, entry);
        }
        Ok(root)
    }

    /// Empties the lower half, passing every page and table in it to `release`.
    /// The hierarchy must not be in use by the processor.
    pub fn release_lower_half(&mut self, mut release: impl FnMut(u64)) {
        self.release_entries(self.root, TOP_LEVEL, UPPER_HALF, &mut release);
    }

    fn release_entries(
        &mut self,
        table: u64,
        level: u32,
        count: usize,
        release: &mut impl FnMut(u64),
    ) {
        for i in 0..count {
            let entry = self.memory.read(table, i);
            if entry & PRESENT == 0 {
                continue;
            }
            let target = entry & ADDRESS;
            if level > 0 {
                self.release_entries(target, level - 1, ENTRIES, release);
            }
            self.memory.write(table, i, 0);
            release(target);
        }
    }

    pub fn map(&mut self, virt: u64, phys: u64, access: Access) -> Result<(), MapError> {
        check_virtual(virt)?;
        check_access(access)?;
        if phys & !ADDRESS != 0 {
            return Err(MapError::BadAddress);
        }
        let mut table = self.root;
        for level in (1..=TOP_LEVEL).rev() {
            let i = index(virt, level);
            let entry = self.memory.read(table, i);
            table = if entry & PRESENT == 0 {
                let next = self.memory.allocate().ok_or(MapError::OutOfMemory)?;
                let flags = PRESENT | WRITABLE | owner(virt);
                self.memory.write(table, i, next | flags);
                next
            } else if entry & LARGE != 0 {
                return Err(MapError::AlreadyMapped);
            } else {
                entry & ADDRESS
            };
        }
        let i = index(virt, 0);
        if self.memory.read(table, i) & PRESENT != 0 {
            return Err(MapError::AlreadyMapped);
        }
        self.memory
            .write(table, i, phys | access.bits() | owner(virt));
        Ok(())
    }

    /// Removes a mapping and returns the physical address it had.
    pub fn unmap(&mut self, virt: u64) -> Result<u64, MapError> {
        let (table, entry) = self.leaf(virt)?;
        self.memory.write(table, index(virt, 0), 0);
        Ok(entry & ADDRESS)
    }

    pub fn protect(&mut self, virt: u64, access: Access) -> Result<(), MapError> {
        check_access(access)?;
        let (table, entry) = self.leaf(virt)?;
        let entry = entry & ADDRESS | access.bits() | owner(virt);
        self.memory.write(table, index(virt, 0), entry);
        Ok(())
    }

    /// The physical address and effective access for any address, aligned or not.
    pub fn translate(&self, virt: u64) -> Option<(u64, Access)> {
        check_virtual(virt / PAGE_SIZE * PAGE_SIZE).ok()?;
        let mut table = self.root;
        let (mut writable, mut executable) = (true, true);
        for level in (0..=TOP_LEVEL).rev() {
            let entry = self.memory.read(table, index(virt, level));
            if entry & PRESENT == 0 {
                return None;
            }
            // A restriction at any level applies to everything below it.
            writable &= entry & WRITABLE != 0;
            executable &= entry & NO_EXECUTE == 0;
            if level == 0 || entry & LARGE != 0 {
                let offset = virt & ((PAGE_SIZE << (9 * level)) - 1);
                let base = entry & ADDRESS & !((PAGE_SIZE << (9 * level)) - 1);
                let uncached = entry & UNCACHED == UNCACHED;
                let access = Access {
                    writable,
                    executable,
                    uncached,
                };
                return Some((base + offset, access));
            }
            table = entry & ADDRESS;
        }
        None
    }

    /// Finds the last-level table and entry for a mapped page, splitting a
    /// 2 MiB page if one is in the way.
    fn leaf(&mut self, virt: u64) -> Result<(u64, u64), MapError> {
        check_virtual(virt)?;
        let mut table = self.root;
        for level in (1..=TOP_LEVEL).rev() {
            let i = index(virt, level);
            let entry = self.memory.read(table, i);
            if entry & PRESENT == 0 {
                return Err(MapError::NotMapped);
            }
            table = if entry & LARGE == 0 {
                entry & ADDRESS
            } else if level == 1 {
                let small = self.split(entry)?;
                self.memory
                    .write(table, i, small | PRESENT | WRITABLE | owner(virt));
                small
            } else {
                return Err(MapError::UnsupportedPageSize);
            };
        }
        let entry = self.memory.read(table, index(virt, 0));
        if entry & PRESENT == 0 {
            return Err(MapError::NotMapped);
        }
        Ok((table, entry))
    }

    /// Builds a table of 4 KiB pages equivalent to one 2 MiB page.
    fn split(&mut self, large: u64) -> Result<u64, MapError> {
        let table = self.memory.allocate().ok_or(MapError::OutOfMemory)?;
        let base = large & ADDRESS & !(LARGE_PAGE_SIZE - 1);
        let flags = large & (PRESENT | WRITABLE | USER | UNCACHED | NO_EXECUTE);
        for i in 0..ENTRIES {
            let page = base + i as u64 * PAGE_SIZE;
            self.memory.write(table, i, page | flags);
        }
        Ok(table)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::collections::btree_map::{BTreeMap, Entry};

    const HIGH: u64 = 0xFFFF_8000_0000_0000;
    const EXECUTE: Access = Access {
        executable: true,
        ..Access::READ_ONLY
    };

    struct Simulated {
        tables: HashMap<u64, [u64; ENTRIES]>,
        next: u64,
        limit: usize,
    }

    impl TableMemory for Simulated {
        fn allocate(&mut self) -> Option<u64> {
            if self.tables.len() == self.limit {
                return None;
            }
            self.next += PAGE_SIZE;
            self.tables.insert(self.next, [0; ENTRIES]);
            Some(self.next)
        }
        fn read(&self, table: u64, index: usize) -> u64 {
            self.tables[&table][index]
        }
        fn write(&mut self, table: u64, index: usize, entry: u64) {
            self.tables.get_mut(&table).unwrap()[index] = entry;
        }
    }

    fn mapper(limit: usize) -> Mapper<Simulated> {
        let mut memory = Simulated {
            tables: HashMap::new(),
            next: 0x10_0000,
            limit,
        };
        let root = memory.allocate().unwrap();
        Mapper::new(root, memory)
    }

    /// Maps 2 MiB at `HIGH` as the loader does: no-execute only at the top.
    fn with_large_page() -> Mapper<Simulated> {
        let mut m = mapper(100);
        let third = m.memory.allocate().unwrap();
        let second = m.memory.allocate().unwrap();
        let root = m.root;
        m.memory
            .write(root, 256, third | PRESENT | WRITABLE | NO_EXECUTE);
        m.memory.write(third, 0, second | PRESENT | WRITABLE);
        m.memory
            .write(second, 0, 0x4000_0000 | PRESENT | WRITABLE | LARGE);
        m
    }

    /// Whether every level on the way to `virt` allows user mode.
    fn user_can_reach(m: &Mapper<Simulated>, virt: u64) -> bool {
        let mut table = m.root;
        (0..=TOP_LEVEL).rev().all(|level| {
            let entry = m.memory.read(table, index(virt, level));
            table = entry & ADDRESS;
            entry & USER != 0
        })
    }

    #[test]
    fn only_the_lower_half_is_open_to_programs() {
        let mut m = mapper(100);
        for access in [Access::READ_ONLY, Access::READ_WRITE, EXECUTE] {
            for virt in [0x40_0000, 0x7FFF_FFFF_F000] {
                m.map(virt, 0x5000, access).unwrap();
                assert!(user_can_reach(&m, virt));
                m.protect(virt, Access::READ_ONLY).unwrap();
                assert!(user_can_reach(&m, virt));
                m.unmap(virt).unwrap();
            }
            for virt in [HIGH, 0xFFFF_FFFF_FFFF_F000] {
                m.map(virt, 0x5000, access).unwrap();
                m.protect(virt, Access::READ_WRITE).unwrap();
                let mut table = m.root;
                for level in (0..=TOP_LEVEL).rev() {
                    let entry = m.memory.read(table, index(virt, level));
                    assert_eq!(entry & USER, 0);
                    table = entry & ADDRESS;
                }
                m.unmap(virt).unwrap();
            }
        }
    }

    #[test]
    fn user_roots_share_the_kernel_and_nothing_else() {
        let mut m = mapper(100);
        m.prepare(HIGH).unwrap();
        assert!(m.is_prepared(HIGH) && !m.is_prepared(0));
        m.map(0x1000, 0x9000, Access::READ_ONLY).unwrap();
        let kernel = m.root;
        let user = m.new_user_root().unwrap();
        // Mapped afterwards, below an entry that already existed.
        m.map(HIGH, 0x5000, Access::READ_WRITE).unwrap();
        m.root = user;
        assert_eq!(m.translate(HIGH), Some((0x5000, Access::READ_WRITE)));
        assert_eq!(m.translate(0x1000), None);
        m.map(0x2000, 0x6000, Access::READ_ONLY).unwrap();
        m.root = kernel;
        assert_eq!(m.translate(0x2000), None);
    }

    #[test]
    fn releasing_returns_each_page_and_table_once() {
        let mut m = mapper(100);
        m.map(HIGH, 0x5000, Access::READ_WRITE).unwrap();
        let tables = m.memory.tables.len();
        for (i, virt) in [0x1000, 0x2000, 0x7FFF_FFFF_F000].into_iter().enumerate() {
            m.map(virt, 0x100_0000 + i as u64 * PAGE_SIZE, EXECUTE)
                .unwrap();
        }
        let added = m.memory.tables.len() - tables;
        let mut released = Vec::new();
        m.release_lower_half(|frame| released.push(frame));
        assert_eq!(released.len(), added + 3);
        released.sort();
        released.dedup();
        assert_eq!(released.len(), added + 3);
        assert_eq!(m.translate(0x1000), None);
        assert!(m.translate(HIGH).is_some());
        m.release_lower_half(|_| panic!("released twice"));
    }

    #[test]
    fn maps_translates_protects_and_unmaps() {
        let mut m = mapper(100);
        assert_eq!(m.translate(HIGH), None);
        m.map(HIGH, 0x5000, Access::DEVICE).unwrap();
        assert_eq!(m.translate(HIGH + 0x123), Some((0x5123, Access::DEVICE)));
        m.protect(HIGH, EXECUTE).unwrap();
        assert_eq!(m.translate(HIGH), Some((0x5000, EXECUTE)));
        assert_eq!(m.unmap(HIGH), Ok(0x5000));
        assert_eq!(m.translate(HIGH), None);
        assert_eq!(m.unmap(HIGH), Err(MapError::NotMapped));
    }

    #[test]
    fn rejects_bad_requests() {
        let mut m = mapper(100);
        let rw = Access::READ_WRITE;
        let rwx = Access {
            executable: true,
            ..rw
        };
        for bad in [HIGH + 1, 0x0000_8000_0000_0000, 0x1234_0000_0000_0000] {
            assert_eq!(m.map(bad, 0, rw), Err(MapError::BadAddress));
            assert_eq!(m.unmap(bad), Err(MapError::BadAddress));
        }
        for bad in [0x123, 1 << 52] {
            assert_eq!(m.map(HIGH, bad, rw), Err(MapError::BadAddress));
        }
        assert_eq!(m.map(HIGH, 0, rwx), Err(MapError::WritableAndExecutable));
        m.map(HIGH, 0x1000, rw).unwrap();
        assert_eq!(m.map(HIGH, 0x2000, rw), Err(MapError::AlreadyMapped));
        assert_eq!(m.protect(HIGH, rwx), Err(MapError::WritableAndExecutable));
        assert_eq!(m.translate(HIGH), Some((0x1000, rw)));
    }

    #[test]
    fn running_out_of_memory_leaves_mappings_intact() {
        let mut m = mapper(4);
        m.map(HIGH, 0x1000, Access::READ_WRITE).unwrap();
        assert_eq!(
            m.map(0x1000, 0x2000, Access::READ_WRITE),
            Err(MapError::OutOfMemory)
        );
        assert_eq!(m.relocate(), Err(MapError::OutOfMemory));
        assert_eq!(m.translate(HIGH), Some((0x1000, Access::READ_WRITE)));
    }

    #[test]
    fn splitting_a_large_page_changes_only_the_target() {
        let mut m = with_large_page();
        let target = HIGH + 7 * PAGE_SIZE;
        assert_eq!(
            m.map(target, 0, Access::READ_ONLY),
            Err(MapError::AlreadyMapped)
        );
        assert_eq!(m.unmap(target), Ok(0x4000_7000));
        for page in 0..ENTRIES as u64 {
            let expected =
                (page != 7).then_some((0x4000_0000 + page * PAGE_SIZE, Access::READ_WRITE));
            assert_eq!(m.translate(HIGH + page * PAGE_SIZE), expected);
        }
    }

    #[test]
    fn relocation_preserves_mappings_and_abandons_old_tables() {
        let mut m = with_large_page();
        m.map(0x7000, 0x9000, EXECUTE).unwrap();
        let old: Vec<u64> = m.memory.tables.keys().copied().collect();
        m.relocate().unwrap();
        for table in old {
            m.memory.tables.remove(&table);
        }
        assert_eq!(m.translate(0x7000), Some((0x9000, EXECUTE)));
        assert_eq!(
            m.translate(HIGH + 0x12_3456),
            Some((0x4012_3456, Access::READ_WRITE))
        );
    }

    #[test]
    fn random_operations_match_a_model() {
        let mut m = mapper(10_000);
        let mut model: BTreeMap<u64, (u64, Access)> = BTreeMap::new();
        let mut state = 0xD1B5_4A32_D192_ED03u64;
        for _ in 0..200_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            // Few enough pages to collide, spread across every table level.
            let spread = [0, 1 << 12, 1 << 21, 1 << 30, 1 << 39];
            let virt = HIGH
                + spread[(state >> 8) as usize % 5]
                + spread[(state >> 16) as usize % 5] * ((state >> 24) % 3);
            let access =
                [Access::READ_ONLY, Access::READ_WRITE, EXECUTE][(state >> 32) as usize % 3];
            let phys = (state >> 40) * PAGE_SIZE;
            match state % 3 {
                0 => {
                    let expected = match model.entry(virt) {
                        Entry::Occupied(_) => Err(MapError::AlreadyMapped),
                        Entry::Vacant(slot) => {
                            slot.insert((phys, access));
                            Ok(())
                        }
                    };
                    assert_eq!(m.map(virt, phys, access), expected);
                }
                1 => {
                    let expected = model.remove(&virt).map(|(p, _)| p);
                    assert_eq!(m.unmap(virt), expected.ok_or(MapError::NotMapped));
                }
                _ => {
                    let expected = model.get_mut(&virt).map(|e| e.1 = access);
                    assert_eq!(m.protect(virt, access), expected.ok_or(MapError::NotMapped));
                }
            }
            assert_eq!(m.translate(virt), model.get(&virt).copied());
        }
    }
}
