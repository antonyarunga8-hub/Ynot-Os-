//! The contract between the Ynot OS boot loader and the kernel.
//!
//! The loader enters the kernel with the *direct-map virtual address* of a
//! [`BootInfo`] in the first integer argument register, interrupts disabled,
//! and all boot services gone. Any change to a type here that alters its layout
//! or meaning must increment [`VERSION`].
#![cfg_attr(not(test), no_std)]

/// "YNOTBOOT" in ASCII.
pub const MAGIC: u64 = u64::from_be_bytes(*b"YNOTBOOT");
pub const VERSION: u32 = 2;

/// Virtual address at which physical address zero is mapped.
pub const DIRECT_MAP_BASE: u64 = 0xFFFF_8000_0000_0000;
/// One top-level page-table entry: the most the direct map can cover.
pub const DIRECT_MAP_LIMIT: u64 = 512 << 30;
/// Lowest virtual address a kernel image may occupy.
pub const KERNEL_BASE: u64 = 0xFFFF_FFFF_8000_0000;

pub const PAGE_SIZE: u64 = 4096;

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct BootInfo {
    pub magic: u64,
    pub version: u32,
    /// `size_of::<BootInfo>()` as the loader saw it.
    pub size: u32,
    pub direct_map_base: u64,
    /// Bytes of physical address space, from zero, that the direct map covers.
    pub direct_map_size: u64,
    pub kernel_phys_base: u64,
    pub kernel_phys_size: u64,
    /// Physical address of an array of [`MemoryRegion`].
    pub regions_phys: u64,
    pub regions_len: u64,
    /// Physical address of the UTF-8 command line (not NUL terminated).
    pub cmdline_phys: u64,
    pub cmdline_len: u64,
    /// Physical address of the program archive.
    pub programs_phys: u64,
    pub programs_len: u64,
    /// ACPI 2.0+ root pointer, or zero.
    pub rsdp_phys: u64,
    pub framebuffer: Framebuffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProtocolError {
    BadMagic,
    VersionMismatch,
    SizeMismatch,
}

impl BootInfo {
    pub fn validate(&self) -> Result<(), ProtocolError> {
        if self.magic != MAGIC {
            Err(ProtocolError::BadMagic)
        } else if self.version != VERSION {
            Err(ProtocolError::VersionMismatch)
        } else if self.size as usize != size_of::<Self>() {
            Err(ProtocolError::SizeMismatch)
        } else {
            Ok(())
        }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelFormat(pub u32);

impl PixelFormat {
    /// No usable linear framebuffer.
    pub const NONE: Self = Self(0);
    /// Bytes in memory: red, green, blue, unused.
    pub const RGBX: Self = Self(1);
    /// Bytes in memory: blue, green, red, unused.
    pub const BGRX: Self = Self(2);
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Framebuffer {
    pub phys: u64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    /// Pixels per scan line; at least `width`.
    pub stride: u32,
    pub format: PixelFormat,
}

impl Framebuffer {
    pub const NONE: Self = Self {
        phys: 0,
        size: 0,
        width: 0,
        height: 0,
        stride: 0,
        format: PixelFormat::NONE,
    };

    /// True when the geometry is coherent and fits inside `size` bytes.
    pub fn is_usable(&self) -> bool {
        let known = matches!(self.format, PixelFormat::RGBX | PixelFormat::BGRX);
        let bytes = (self.stride as u64)
            .checked_mul(self.height as u64)
            .and_then(|pixels| pixels.checked_mul(4));
        known
            && self.phys != 0
            && self.width != 0
            && self.height != 0
            && self.stride >= self.width
            && bytes.is_some_and(|b| b <= self.size)
    }
}

/// An open set of values rather than an `enum`, because it crosses a binary
/// boundary and an unknown discriminant in a Rust `enum` is undefined behaviour.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryKind(pub u32);

impl MemoryKind {
    pub const RESERVED: Self = Self(0);
    /// Free for the kernel to use immediately.
    pub const USABLE: Self = Self(1);
    /// Loader code, page tables, boot information and the kernel image.
    pub const LOADER: Self = Self(2);
    pub const ACPI_RECLAIMABLE: Self = Self(3);
    pub const ACPI_NVS: Self = Self(4);
    pub const FIRMWARE_RUNTIME: Self = Self(5);
    pub const MMIO: Self = Self(6);

    pub fn name(self) -> &'static str {
        match self {
            Self::USABLE => "usable",
            Self::LOADER => "loader+kernel",
            Self::ACPI_RECLAIMABLE => "acpi-reclaimable",
            Self::ACPI_NVS => "acpi-nvs",
            Self::FIRMWARE_RUNTIME => "firmware-runtime",
            Self::MMIO => "mmio",
            _ => "reserved",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryRegion {
    pub start: u64,
    pub len: u64,
    pub kind: MemoryKind,
    pub reserved: u32,
}

impl MemoryRegion {
    pub const fn new(start: u64, len: u64, kind: MemoryKind) -> Self {
        Self {
            start,
            len,
            kind,
            reserved: 0,
        }
    }

    pub const fn end(&self) -> u64 {
        self.start.saturating_add(self.len)
    }
}

/// Builds a region list in place, merging neighbours of the same kind.
pub struct RegionList<'a> {
    storage: &'a mut [MemoryRegion],
    len: usize,
}

impl<'a> RegionList<'a> {
    pub fn new(storage: &'a mut [MemoryRegion]) -> Self {
        Self { storage, len: 0 }
    }

    /// Returns `false` if the region had to be dropped because storage is full.
    /// Dropping is safe: the kernel never touches memory it was not told about.
    pub fn push(&mut self, region: MemoryRegion) -> bool {
        if region.len == 0 {
            return true;
        }
        if let Some(last) = self.len.checked_sub(1).map(|i| &mut self.storage[i])
            && last.kind == region.kind
            && last.end() == region.start
        {
            last.len += region.len;
            return true;
        }
        match self.storage.get_mut(self.len) {
            Some(slot) => {
                *slot = region;
                self.len += 1;
                true
            }
            None => false,
        }
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: MemoryRegion = MemoryRegion::new(0, 0, MemoryKind::RESERVED);

    fn info() -> BootInfo {
        BootInfo {
            magic: MAGIC,
            version: VERSION,
            size: size_of::<BootInfo>() as u32,
            direct_map_base: DIRECT_MAP_BASE,
            direct_map_size: 4 << 30,
            kernel_phys_base: 0,
            kernel_phys_size: 0,
            regions_phys: 0,
            regions_len: 0,
            cmdline_phys: 0,
            cmdline_len: 0,
            programs_phys: 0,
            programs_len: 0,
            rsdp_phys: 0,
            framebuffer: Framebuffer::NONE,
        }
    }

    #[test]
    fn layout_is_fixed() {
        // A failure here means VERSION must be incremented.
        assert_eq!(size_of::<BootInfo>(), 136);
        assert_eq!(size_of::<MemoryRegion>(), 24);
        assert_eq!(core::mem::offset_of!(BootInfo, framebuffer), 104);
    }

    #[test]
    fn validation_rejects_each_mismatch() {
        assert_eq!(info().validate(), Ok(()));
        let bad = BootInfo { magic: 0, ..info() };
        assert_eq!(bad.validate(), Err(ProtocolError::BadMagic));
        let bad = BootInfo {
            version: VERSION + 1,
            ..info()
        };
        assert_eq!(bad.validate(), Err(ProtocolError::VersionMismatch));
        let bad = BootInfo { size: 8, ..info() };
        assert_eq!(bad.validate(), Err(ProtocolError::SizeMismatch));
    }

    #[test]
    fn regions_merge_only_when_adjacent_and_same_kind() {
        let mut storage = [EMPTY; 4];
        let mut list = RegionList::new(&mut storage);
        assert!(list.push(MemoryRegion::new(0x0000, 0x1000, MemoryKind::USABLE)));
        assert!(list.push(MemoryRegion::new(0x1000, 0x1000, MemoryKind::USABLE)));
        assert!(list.push(MemoryRegion::new(0x2000, 0x1000, MemoryKind::LOADER)));
        assert!(list.push(MemoryRegion::new(0x4000, 0x1000, MemoryKind::LOADER)));
        assert!(list.push(MemoryRegion::new(0x9000, 0, MemoryKind::MMIO)));
        assert_eq!(list.len(), 3);
        assert_eq!(storage[0], MemoryRegion::new(0, 0x2000, MemoryKind::USABLE));
    }

    #[test]
    fn full_region_list_reports_the_drop() {
        let mut storage = [EMPTY; 1];
        let mut list = RegionList::new(&mut storage);
        assert!(list.push(MemoryRegion::new(0x0000, 0x1000, MemoryKind::USABLE)));
        assert!(!list.push(MemoryRegion::new(0x5000, 0x1000, MemoryKind::USABLE)));
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn framebuffer_geometry_is_checked() {
        let good = Framebuffer {
            phys: 0x8000_0000,
            size: 1024 * 768 * 4,
            width: 1024,
            height: 768,
            stride: 1024,
            format: PixelFormat::BGRX,
        };
        assert!(good.is_usable());
        assert!(!Framebuffer::NONE.is_usable());
        assert!(
            !Framebuffer {
                size: good.size - 1,
                ..good
            }
            .is_usable()
        );
        assert!(
            !Framebuffer {
                stride: 1000,
                ..good
            }
            .is_usable()
        );
        assert!(
            !Framebuffer {
                format: PixelFormat(9),
                ..good
            }
            .is_usable()
        );
        let huge = Framebuffer {
            stride: u32::MAX,
            height: u32::MAX,
            ..good
        };
        assert!(!huge.is_usable());
    }
}
