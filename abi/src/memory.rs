//! Memory that programs can share.

use crate::{PROGRAM_END, STACK_SIZE, STACK_TOP};

/// The largest piece of shared memory, in bytes.
pub const MAX_MEMORY: usize = 16 << 20;
/// How many pieces a program can have mapped at once.
pub const MAX_REGIONS: usize = 32;
pub const PAGE: usize = 4096;

/// Shared memory appears in one of the regions that start here. Each is twice
/// as large as it needs to be, so the memory after it is never mapped.
pub const REGIONS_START: u64 = 0x100_0000_0000;
const REGION_SIZE: u64 = 2 * MAX_MEMORY as u64;

const _: () = {
    let end = region_address(MAX_REGIONS);
    assert!(PROGRAM_END < REGIONS_START && end < STACK_TOP - STACK_SIZE);
};

pub const fn region_address(region: usize) -> u64 {
    REGIONS_START + region as u64 * REGION_SIZE
}

/// The region that starts at this address.
pub fn region_at(address: u64) -> Option<usize> {
    (0..MAX_REGIONS).find(|region| region_address(*region) == address)
}

/// What the kernel says about memory that it has just mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub region: usize,
    pub pages: usize,
    pub writable: bool,
}

const WRITABLE: u64 = 1 << 63;

impl Mapping {
    pub fn encode(self) -> u64 {
        let writable = if self.writable { WRITABLE } else { 0 };
        writable | (self.region as u64) << 32 | self.pages as u64
    }

    pub fn decode(value: u64) -> Self {
        Self {
            region: (value >> 32) as usize & 0xFFFF,
            pages: value as u32 as usize,
            writable: value & WRITABLE != 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mappings_survive_encoding() {
        for region in [0, 1, MAX_REGIONS - 1] {
            for pages in [1, MAX_MEMORY / PAGE] {
                for writable in [false, true] {
                    let mapping = Mapping {
                        region,
                        pages,
                        writable,
                    };
                    assert_eq!(Mapping::decode(mapping.encode()), mapping);
                }
            }
        }
    }

    #[test]
    fn only_the_start_of_a_region_names_it() {
        assert_eq!(region_at(region_address(5)), Some(5));
        assert_eq!(region_at(region_address(5) + 1), None);
        assert_eq!(region_at(region_address(MAX_REGIONS)), None);
        assert_eq!(region_at(0), None);
    }
}
