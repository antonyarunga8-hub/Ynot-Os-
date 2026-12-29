//! Ynot OS boot loader.
//!
//! Reads the kernel from the EFI system partition, maps it with W^X
//! permissions, leaves boot services and enters the kernel using the contract
//! in `ynot-boot-protocol`.
#![no_std]
#![no_main]

mod paging;
mod uefi;

use core::arch::asm;
use core::ffi::c_void;
use core::fmt::{self, Write};
use core::ptr;
use core::slice;
use paging::PageTables;
use uefi::*;
use ynot_boot_protocol::{
    BootInfo, DIRECT_MAP_BASE, DIRECT_MAP_LIMIT, Framebuffer, KERNEL_BASE, MAGIC, MemoryKind,
    MemoryRegion, PAGE_SIZE, PixelFormat, RegionList, VERSION,
};
use ynot_elf::{ElfError, Image};

const KERNEL_PATH: &str = "\\YNOT\\KERNEL.ELF";
const CMDLINE_PATH: &str = "\\YNOT\\CMDLINE.TXT";
const PROGRAMS_PATH: &str = "\\YNOT\\PROGRAMS.BIN";
const MAX_PROGRAMS_BYTES: u64 = 16 << 20;
const MAX_KERNEL_BYTES: u64 = 64 << 20;
const MAX_CMDLINE_BYTES: u64 = PAGE_SIZE;
const MAP_PAGES: usize = 32;
const REGION_PAGES: usize = 16;

pub enum BootError {
    Firmware(&'static str, Status),
    KernelImage(ElfError),
    TooLarge(&'static str),
    UnsupportedCpu(&'static str),
}

impl fmt::Display for BootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Firmware(what, status) => write!(f, "{what}: firmware status {:#x}", status.0),
            Self::KernelImage(error) => write!(f, "kernel image rejected: {error:?}"),
            Self::TooLarge(what) => write!(f, "{what} is too large"),
            Self::UnsupportedCpu(what) => write!(f, "unsupported processor state: {what}"),
        }
    }
}

/// Boot services, valid until [`Firmware::exit`].
pub struct Firmware {
    image: Handle,
    table: *const SystemTable,
}

struct FileData {
    phys: u64,
    len: usize,
}

impl Firmware {
    fn system(&self) -> &SystemTable {
        // SAFETY: firmware passes a valid system table to the entry point, and
        // it stays valid while boot services are running.
        unsafe { &*self.table }
    }

    fn boot(&self) -> &BootServices {
        // SAFETY: as for `system`.
        unsafe { &*self.system().boot_services }
    }

    fn print(&self, args: fmt::Arguments<'_>) {
        // Console failure is not a reason to stop booting.
        let _ = Screen(self.system().con_out).write_fmt(args);
    }

    pub fn allocate_zeroed(&self, pages: usize) -> Result<u64, BootError> {
        let mut address = 0;
        // SAFETY: `address` is a valid out pointer. On success firmware gives
        // us exclusive, identity-mapped ownership of `pages` pages.
        unsafe {
            (self.boot().allocate_pages)(
                ALLOCATE_ANY_PAGES,
                memory::LOADER_DATA,
                pages,
                &mut address,
            )
            .ok()
            .map_err(|s| BootError::Firmware("allocating memory", s))?;
            ptr::write_bytes(address as *mut u8, 0, pages * PAGE_SIZE as usize);
        }
        Ok(address)
    }

    fn open_volume(&self) -> Result<*mut File, BootError> {
        let mut image: *mut c_void = ptr::null_mut();
        let mut fs: *mut c_void = ptr::null_mut();
        let mut root = ptr::null_mut();
        // SAFETY: each protocol pointer is used only after firmware reports
        // success, and with the type its GUID identifies.
        unsafe {
            (self.boot().handle_protocol)(self.image, &LOADED_IMAGE, &mut image)
                .ok()
                .map_err(|s| BootError::Firmware("finding the boot device", s))?;
            let device = (*image.cast::<LoadedImage>()).device;
            (self.boot().handle_protocol)(device, &SIMPLE_FILE_SYSTEM, &mut fs)
                .ok()
                .map_err(|s| BootError::Firmware("finding the boot file system", s))?;
            let fs = fs.cast::<FileSystem>();
            ((*fs).open_volume)(fs, &mut root)
                .ok()
                .map_err(|s| BootError::Firmware("opening the boot volume", s))?;
        }
        Ok(root)
    }

    fn read_file(
        &self,
        root: *mut File,
        path: &'static str,
        limit: u64,
    ) -> Result<FileData, BootError> {
        let fail = |status| BootError::Firmware(path, status);
        let mut name = [0u16; 64];
        // The final element stays zero, terminating the string.
        for (slot, unit) in name[..63].iter_mut().zip(path.encode_utf16()) {
            *slot = unit;
        }

        let mut file: *mut File = ptr::null_mut();
        // SAFETY: `root` came from `open_volume`; `file` is used only after a
        // successful open; the buffer holds at least `size` bytes.
        unsafe {
            ((*root).open)(root, &mut file, name.as_ptr(), FILE_MODE_READ, 0)
                .ok()
                .map_err(fail)?;
            let mut size = 0;
            // Seeking to u64::MAX means "end of file".
            ((*file).set_position)(file, u64::MAX).ok().map_err(fail)?;
            ((*file).get_position)(file, &mut size).ok().map_err(fail)?;
            ((*file).set_position)(file, 0).ok().map_err(fail)?;
            if size > limit {
                return Err(BootError::TooLarge(path));
            }
            let size = size as usize;
            let phys = self.allocate_zeroed(size.div_ceil(PAGE_SIZE as usize).max(1))?;
            let mut done = 0;
            while done < size {
                let mut chunk = size - done;
                ((*file).read)(file, &mut chunk, (phys as *mut u8).add(done))
                    .ok()
                    .map_err(fail)?;
                if chunk == 0 {
                    return Err(fail(Status::LOAD_ERROR));
                }
                done += chunk;
            }
            // Nothing useful can be done if closing a read-only file fails.
            let _ = ((*file).close)(file);
            Ok(FileData { phys, len: size })
        }
    }

    fn framebuffer(&self) -> Framebuffer {
        let mut found: *mut c_void = ptr::null_mut();
        // SAFETY: the pointers are read only after a successful lookup, and the
        // specification guarantees that `mode` and `info` are then valid.
        let (mode, info) = unsafe {
            let status =
                (self.boot().locate_protocol)(&GRAPHICS_OUTPUT, ptr::null_mut(), &mut found);
            if status != Status::SUCCESS {
                return Framebuffer::NONE;
            }
            let mode = &*(*found.cast::<GraphicsOutput>()).mode;
            (mode, &*mode.info)
        };
        let framebuffer = Framebuffer {
            phys: mode.framebuffer_base,
            size: mode.framebuffer_size as u64,
            width: info.width,
            height: info.height,
            stride: info.stride,
            format: match info.format {
                0 => PixelFormat::RGBX,
                1 => PixelFormat::BGRX,
                _ => PixelFormat::NONE,
            },
        };
        let reachable = framebuffer
            .phys
            .checked_add(framebuffer.size)
            .is_some_and(|end| end <= DIRECT_MAP_LIMIT);
        if framebuffer.is_usable() && reachable {
            framebuffer
        } else {
            Framebuffer::NONE
        }
    }

    fn rsdp(&self) -> u64 {
        let system = self.system();
        if system.config_table.is_null() {
            return 0;
        }
        // SAFETY: firmware describes the array with this pointer and length.
        let entries = unsafe { slice::from_raw_parts(system.config_table, system.config_entries) };
        entries
            .iter()
            .find(|e| e.guid == ACPI_20_TABLE)
            .map_or(0, |e| e.table as u64)
    }

    fn memory_map(&self, buffer: u64) -> Result<MemoryMap, Status> {
        let mut map = MemoryMap {
            buffer,
            len: MAP_PAGES * PAGE_SIZE as usize,
            stride: 0,
            key: 0,
        };
        let mut version = 0;
        // SAFETY: `buffer` is an allocation of `map.len` bytes.
        unsafe {
            (self.boot().get_memory_map)(
                &mut map.len,
                buffer as *mut MemoryDescriptor,
                &mut map.key,
                &mut map.stride,
                &mut version,
            )
        }
        .ok()?;
        Ok(map)
    }

    /// Ends boot services. Firmware may change the memory map while handling
    /// the call, which invalidates the key, so the specification requires a
    /// retry with a fresh map.
    fn exit(self, buffer: u64) -> Result<MemoryMap, Status> {
        let mut last = Status::LOAD_ERROR;
        for _ in 0..4 {
            let map = self.memory_map(buffer)?;
            // SAFETY: after success `self` is consumed, so no boot service can
            // be called again.
            match unsafe { (self.boot().exit_boot_services)(self.image, map.key) }.ok() {
                Ok(()) => return Ok(map),
                Err(status) => last = status,
            }
        }
        Err(last)
    }
}

struct MemoryMap {
    buffer: u64,
    len: usize,
    stride: usize,
    key: usize,
}

impl MemoryMap {
    fn iter(&self) -> impl Iterator<Item = MemoryDescriptor> + '_ {
        // The stride may exceed the size of the structure we know about.
        (0..self.len / self.stride).map(|i| {
            // SAFETY: firmware wrote `len / stride` descriptors at this stride.
            unsafe { ((self.buffer as usize + i * self.stride) as *const MemoryDescriptor).read() }
        })
    }

    /// End of the highest region that is RAM rather than device space.
    fn ram_end(&self) -> u64 {
        self.iter()
            .filter(|d| {
                kind_of(d.kind) != MemoryKind::RESERVED && kind_of(d.kind) != MemoryKind::MMIO
            })
            .map(|d| {
                d.physical_start
                    .saturating_add(d.pages.saturating_mul(PAGE_SIZE))
            })
            .max()
            .unwrap_or(0)
    }
}

/// Classifies firmware memory as it will be *after* boot services end.
fn kind_of(efi: u32) -> MemoryKind {
    match efi {
        memory::CONVENTIONAL | memory::BOOT_SERVICES_CODE | memory::BOOT_SERVICES_DATA => {
            MemoryKind::USABLE
        }
        memory::LOADER_CODE | memory::LOADER_DATA => MemoryKind::LOADER,
        memory::RUNTIME_SERVICES_CODE | memory::RUNTIME_SERVICES_DATA => {
            MemoryKind::FIRMWARE_RUNTIME
        }
        memory::ACPI_RECLAIM => MemoryKind::ACPI_RECLAIMABLE,
        memory::ACPI_NVS => MemoryKind::ACPI_NVS,
        memory::MMIO | memory::MMIO_PORT_SPACE => MemoryKind::MMIO,
        _ => MemoryKind::RESERVED,
    }
}

struct Screen(*mut TextOutput);

impl Write for Screen {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let put = |unit: u16| {
            let buffer = [unit, 0];
            // SAFETY: `con_out` is valid while boot services are running and
            // the buffer is NUL terminated.
            unsafe { ((*self.0).output_string)(self.0, buffer.as_ptr()) }
        };
        for unit in text.encode_utf16() {
            if unit == b'\n' as u16 {
                put(b'\r' as u16);
            }
            put(unit);
        }
        Ok(())
    }
}

/// Four-level paging and no-execute support are assumed by everything else.
fn check_cpu() -> Result<(), BootError> {
    let (cr4, max_extended, features): (u64, u32, u32);
    // SAFETY: reading CR4 and CPUID has no side effects. RBX, which CPUID
    // clobbers and LLVM reserves, is preserved by hand.
    unsafe {
        asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
        asm!("mov {s}, rbx", "cpuid", "mov rbx, {s}", s = out(reg) _,
            inout("eax") 0x8000_0000u32 => max_extended, out("ecx") _, out("edx") _);
        asm!("mov {s}, rbx", "cpuid", "mov rbx, {s}", s = out(reg) _,
            inout("eax") 0x8000_0001u32 => _, out("ecx") _, out("edx") features);
    }
    if cr4 & 1 << 12 != 0 {
        return Err(BootError::UnsupportedCpu("five-level paging is active"));
    }
    if max_extended < 0x8000_0001 || features & 1 << 20 == 0 {
        return Err(BootError::UnsupportedCpu("no-execute pages are missing"));
    }
    Ok(())
}

struct Handoff {
    root_table: u64,
    entry: u64,
    info: u64,
    regions: u64,
    map: u64,
}

fn prepare(firmware: &Firmware) -> Result<Handoff, BootError> {
    check_cpu()?;
    // SAFETY: a zero timeout disables the watchdog; no data is passed.
    // Failure only means that the firmware has no watchdog.
    let _ = unsafe { (firmware.boot().set_watchdog_timer)(0, 0, 0, ptr::null()) };

    let root = firmware.open_volume()?;
    let kernel_file = firmware.read_file(root, KERNEL_PATH, MAX_KERNEL_BYTES)?;
    let cmdline = firmware.read_file(root, CMDLINE_PATH, MAX_CMDLINE_BYTES)?;
    let programs = firmware.read_file(root, PROGRAMS_PATH, MAX_PROGRAMS_BYTES)?;
    // SAFETY: `read_file` initialised exactly this many bytes, and nothing
    // writes to them again.
    let file = unsafe { slice::from_raw_parts(kernel_file.phys as *const u8, kernel_file.len) };
    let image = Image::parse(file, KERNEL_BASE..u64::MAX).map_err(BootError::KernelImage)?;

    let map = firmware.allocate_zeroed(MAP_PAGES)?;
    let ram_end = firmware
        .memory_map(map)
        .map_err(|s| BootError::Firmware("reading the memory map", s))?
        .ram_end();
    // The first 4 GiB are always covered, for firmware tables and devices.
    let direct_map_size = ram_end
        .next_multiple_of(1 << 30)
        .clamp(4 << 30, DIRECT_MAP_LIMIT);

    let mut tables = PageTables::new(firmware)?;
    tables.map_low(0, direct_map_size)?;
    let framebuffer = firmware.framebuffer();
    tables.map_low(framebuffer.phys, framebuffer.phys + framebuffer.size)?;

    let (kernel_virt, kernel_size) = image.span();
    if kernel_size > MAX_KERNEL_BYTES {
        return Err(BootError::TooLarge("kernel memory image"));
    }
    let kernel_phys = firmware.allocate_zeroed((kernel_size / PAGE_SIZE) as usize)?;
    for segment in image.segments() {
        let target = kernel_phys + (segment.vaddr - kernel_virt);
        // SAFETY: the parser guarantees the source range lies inside the file
        // and the target range inside `kernel_size`; the allocations differ.
        unsafe {
            ptr::copy_nonoverlapping(
                file.as_ptr().add(segment.file_offset),
                target as *mut u8,
                segment.file_size,
            );
        }
        for offset in (0..segment.mem_size).step_by(PAGE_SIZE as usize) {
            tables.map_kernel_page(
                segment.vaddr + offset,
                target + offset,
                segment.writable,
                segment.executable,
            )?;
        }
    }

    let regions = firmware.allocate_zeroed(REGION_PAGES)?;
    let info = firmware.allocate_zeroed(1)?;
    // SAFETY: `info` is a zeroed page of its own, aligned and large enough.
    unsafe {
        (info as *mut BootInfo).write(BootInfo {
            magic: MAGIC,
            version: VERSION,
            size: size_of::<BootInfo>() as u32,
            direct_map_base: DIRECT_MAP_BASE,
            direct_map_size,
            kernel_phys_base: kernel_phys,
            kernel_phys_size: kernel_size,
            regions_phys: regions,
            regions_len: 0,
            cmdline_phys: cmdline.phys,
            cmdline_len: cmdline.len as u64,
            programs_phys: programs.phys,
            programs_len: programs.len as u64,
            rsdp_phys: firmware.rsdp(),
            framebuffer,
        });
    }
    firmware.print(format_args!(
        "ynot-loader: kernel {} bytes, entry {:#x}\n",
        kernel_file.len, image.entry
    ));
    Ok(Handoff {
        root_table: tables.root(),
        entry: image.entry,
        info,
        regions,
        map,
    })
}

/// Records the final memory map and enters the kernel. Boot services are gone,
/// so nothing here can report an error.
fn enter_kernel(handoff: Handoff, map: MemoryMap) -> ! {
    let capacity = REGION_PAGES * PAGE_SIZE as usize / size_of::<MemoryRegion>();
    // SAFETY: both allocations were made by `prepare`, are zeroed (a valid
    // state for these types), and are referenced nowhere else.
    let (storage, info) = unsafe {
        (
            slice::from_raw_parts_mut(handoff.regions as *mut MemoryRegion, capacity),
            &mut *(handoff.info as *mut BootInfo),
        )
    };
    let mut regions = RegionList::new(storage);
    for d in map.iter() {
        let len = d.pages.saturating_mul(PAGE_SIZE);
        // A dropped region is never used by the kernel, which is safe.
        let _ = regions.push(MemoryRegion::new(d.physical_start, len, kind_of(d.kind)));
    }
    info.regions_len = regions.len() as u64;

    // SAFETY: the new tables map this code at its current address, the kernel
    // image, and the boot information in the direct map. EFER.NXE is set first
    // because the tables use the no-execute bit, which `check_cpu` verified.
    // The kernel sets up its own stack, so no stack is needed after the switch.
    unsafe {
        asm!(
            "cli",
            "mov ecx, 0xC0000080",
            "rdmsr",
            "or eax, 1 << 11",
            "wrmsr",
            "mov cr3, r8",
            "jmp r9",
            // Fixed registers, so none is overwritten by RDMSR above.
            in("r8") handoff.root_table,
            in("r9") handoff.entry,
            in("rdi") DIRECT_MAP_BASE + handoff.info,
            options(noreturn)
        )
    }
}

fn halt() -> ! {
    loop {
        // SAFETY: stops the processor; there is nothing left to run.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) }
    }
}

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(image: Handle, table: *const SystemTable) -> Status {
    let firmware = Firmware { image, table };
    firmware.print(format_args!(
        "\nynot-loader {}\n",
        env!("CARGO_PKG_VERSION")
    ));
    match prepare(&firmware) {
        Ok(handoff) => match firmware.exit(handoff.map) {
            Ok(map) => enter_kernel(handoff, map),
            // Boot services are in an undefined state, so do not return.
            Err(_) => halt(),
        },
        Err(error) => {
            firmware.print(format_args!("ynot-loader: BOOT FAILED: {error}\n"));
            Status::LOAD_ERROR
        }
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    halt()
}
