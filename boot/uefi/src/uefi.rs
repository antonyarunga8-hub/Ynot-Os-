//! The small part of the UEFI specification (2.10) that the loader uses.
//!
//! Function-table slots the loader never calls are typed as `usize` padding, so
//! that calling one by mistake does not compile.

use core::ffi::c_void;

pub type Handle = *mut c_void;

#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Status(pub usize);

impl Status {
    pub const SUCCESS: Self = Self(0);
    pub const LOAD_ERROR: Self = Self(1 | 1 << 63);

    pub fn ok(self) -> Result<(), Self> {
        if self == Self::SUCCESS {
            Ok(())
        } else {
            Err(self)
        }
    }
}

#[repr(C)]
#[derive(PartialEq, Eq)]
pub struct Guid(pub u32, pub u16, pub u16, pub [u8; 8]);

pub const LOADED_IMAGE: Guid = Guid(
    0x5B1B31A1,
    0x9562,
    0x11D2,
    [0x8E, 0x3F, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
);
pub const SIMPLE_FILE_SYSTEM: Guid = Guid(
    0x964E5B22,
    0x6459,
    0x11D2,
    [0x8E, 0x39, 0x00, 0xA0, 0xC9, 0x69, 0x72, 0x3B],
);
pub const GRAPHICS_OUTPUT: Guid = Guid(
    0x9042A9DE,
    0x23DC,
    0x4A38,
    [0x96, 0xFB, 0x7A, 0xDE, 0xD0, 0x80, 0x51, 0x6A],
);
pub const ACPI_20_TABLE: Guid = Guid(
    0x8868E871,
    0xE4F1,
    0x11D3,
    [0xBC, 0x22, 0x00, 0x80, 0xC7, 0x3C, 0x88, 0x81],
);

#[repr(C)]
pub struct SystemTable {
    header: [u64; 3],
    firmware_vendor: *const u16,
    firmware_revision: u32,
    console_in_handle: Handle,
    con_in: usize,
    console_out_handle: Handle,
    pub con_out: *mut TextOutput,
    stderr_handle: Handle,
    stderr: usize,
    runtime_services: usize,
    pub boot_services: *const BootServices,
    pub config_entries: usize,
    pub config_table: *const ConfigEntry,
}

#[repr(C)]
pub struct ConfigEntry {
    pub guid: Guid,
    pub table: *const c_void,
}

#[repr(C)]
pub struct TextOutput {
    reset: usize,
    pub output_string: unsafe extern "efiapi" fn(*mut Self, *const u16) -> Status,
}

pub const ALLOCATE_ANY_PAGES: u32 = 0;

/// `EFI_MEMORY_TYPE` values.
pub mod memory {
    pub const LOADER_CODE: u32 = 1;
    pub const LOADER_DATA: u32 = 2;
    pub const BOOT_SERVICES_CODE: u32 = 3;
    pub const BOOT_SERVICES_DATA: u32 = 4;
    pub const RUNTIME_SERVICES_CODE: u32 = 5;
    pub const RUNTIME_SERVICES_DATA: u32 = 6;
    pub const CONVENTIONAL: u32 = 7;
    pub const ACPI_RECLAIM: u32 = 9;
    pub const ACPI_NVS: u32 = 10;
    pub const MMIO: u32 = 11;
    pub const MMIO_PORT_SPACE: u32 = 12;
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct MemoryDescriptor {
    pub kind: u32,
    pub physical_start: u64,
    pub virtual_start: u64,
    pub pages: u64,
    pub attributes: u64,
}

#[repr(C)]
pub struct BootServices {
    header: [u64; 3],
    tpl: [usize; 2],
    pub allocate_pages: unsafe extern "efiapi" fn(u32, u32, usize, *mut u64) -> Status,
    free_pages: usize,
    pub get_memory_map: unsafe extern "efiapi" fn(
        *mut usize,
        *mut MemoryDescriptor,
        *mut usize,
        *mut usize,
        *mut u32,
    ) -> Status,
    pool: [usize; 2],
    events: [usize; 6],
    protocol_interfaces: [usize; 3],
    pub handle_protocol: unsafe extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status,
    reserved: usize,
    protocol_lookup: [usize; 4],
    images: [usize; 4],
    pub exit_boot_services: unsafe extern "efiapi" fn(Handle, usize) -> Status,
    monotonic_count: usize,
    stall: usize,
    pub set_watchdog_timer: unsafe extern "efiapi" fn(usize, u64, usize, *const u16) -> Status,
    drivers: [usize; 2],
    open_close: [usize; 3],
    handles: [usize; 2],
    pub locate_protocol:
        unsafe extern "efiapi" fn(*const Guid, *mut c_void, *mut *mut c_void) -> Status,
}

// Offsets from the UEFI specification. A wrong padding count above would call
// an arbitrary firmware function, so check the layout at compile time.
const _: () = {
    use core::mem::offset_of;
    assert!(offset_of!(SystemTable, con_out) == 64);
    assert!(offset_of!(SystemTable, boot_services) == 96);
    assert!(offset_of!(SystemTable, config_table) == 112);
    assert!(offset_of!(BootServices, allocate_pages) == 40);
    assert!(offset_of!(BootServices, get_memory_map) == 56);
    assert!(offset_of!(BootServices, handle_protocol) == 152);
    assert!(offset_of!(BootServices, exit_boot_services) == 232);
    assert!(offset_of!(BootServices, set_watchdog_timer) == 256);
    assert!(offset_of!(BootServices, locate_protocol) == 320);
    assert!(offset_of!(MemoryDescriptor, pages) == 24);
};

#[repr(C)]
pub struct LoadedImage {
    revision: u32,
    parent: Handle,
    system_table: usize,
    pub device: Handle,
}

#[repr(C)]
pub struct FileSystem {
    revision: u64,
    pub open_volume: unsafe extern "efiapi" fn(*mut Self, *mut *mut File) -> Status,
}

pub const FILE_MODE_READ: u64 = 1;

#[repr(C)]
pub struct File {
    revision: u64,
    pub open: unsafe extern "efiapi" fn(*mut Self, *mut *mut Self, *const u16, u64, u64) -> Status,
    pub close: unsafe extern "efiapi" fn(*mut Self) -> Status,
    delete: usize,
    pub read: unsafe extern "efiapi" fn(*mut Self, *mut usize, *mut u8) -> Status,
    write: usize,
    pub get_position: unsafe extern "efiapi" fn(*mut Self, *mut u64) -> Status,
    pub set_position: unsafe extern "efiapi" fn(*mut Self, u64) -> Status,
}

#[repr(C)]
pub struct GraphicsOutput {
    query_mode: usize,
    set_mode: usize,
    blt: usize,
    pub mode: *const GraphicsMode,
}

#[repr(C)]
pub struct GraphicsMode {
    max_mode: u32,
    mode: u32,
    pub info: *const GraphicsInfo,
    info_size: usize,
    pub framebuffer_base: u64,
    pub framebuffer_size: usize,
}

#[repr(C)]
pub struct GraphicsInfo {
    version: u32,
    pub width: u32,
    pub height: u32,
    /// 0 = RGBX, 1 = BGRX, 2 = custom bit masks, 3 = no linear framebuffer.
    pub format: u32,
    masks: [u32; 4],
    pub stride: u32,
}
