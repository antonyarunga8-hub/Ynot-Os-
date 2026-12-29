//! Discovers what the machine contains: ACPI tables and PCI devices.

use crate::sync::KernelLock;
use crate::{cpu, ioapic, keyboard, virtio_block};
use crate::{error, info};
use ynot_boot_protocol::{BootInfo, MemoryKind, MemoryRegion};
use ynot_kernel_core::acpi::{PhysicalMemory, Tables};
use ynot_kernel_core::pci::{self, Address, ConfigSpace};

/// Memory that firmware reported as holding its tables.
struct FirmwareMemory<'a> {
    info: &'a BootInfo,
    regions: &'a [MemoryRegion],
}

impl PhysicalMemory for FirmwareMemory<'_> {
    fn read(&self, address: u64, buffer: &mut [u8]) -> Option<()> {
        let end = address.checked_add(buffer.len() as u64)?;
        let allowed = |region: &&MemoryRegion| {
            let firmware = matches!(
                region.kind,
                MemoryKind::ACPI_RECLAIMABLE | MemoryKind::ACPI_NVS | MemoryKind::FIRMWARE_RUNTIME
            );
            firmware && address >= region.start && end <= region.end()
        };
        self.regions.iter().find(allowed)?;
        if end > self.info.direct_map_size {
            return None;
        }
        let source = (self.info.direct_map_base + address) as *const u8;
        // SAFETY: the range is RAM that the frame allocator never owns, and the
        // direct map covers it.
        unsafe { source.copy_to_nonoverlapping(buffer.as_mut_ptr(), buffer.len()) };
        Some(())
    }
}

/// The original way to reach PCI configuration space: an address port and a
/// data port. It covers the first 256 bytes of each function, on every chipset.
pub struct Ports;

/// An access takes two steps, which must not be interleaved.
static ACCESS: KernelLock<()> = KernelLock::new(());

const CONFIG_ADDRESS: u16 = 0xCF8;
const CONFIG_DATA: u16 = 0xCFC;

fn selector(address: Address, offset: u8) -> u32 {
    1 << 31
        | (address.bus as u32) << 16
        | (address.device as u32 & 31) << 11
        | (address.function as u32 & 7) << 8
        | offset as u32 & 0xFC
}

impl ConfigSpace for Ports {
    fn read(&self, address: Address, offset: u8) -> u32 {
        let _access = ACCESS.lock();
        // SAFETY: these ports belong to the PCI host bridge, and reading
        // configuration space does not affect memory.
        unsafe {
            cpu::out32(CONFIG_ADDRESS, selector(address, offset));
            cpu::in32(CONFIG_DATA)
        }
    }
}

/// For drivers, which must own the device and know what the register does.
pub fn write_config(address: Address, offset: u8, value: u32) {
    let _access = ACCESS.lock();
    // SAFETY: as for reading, given what callers promise.
    unsafe {
        cpu::out32(CONFIG_ADDRESS, selector(address, offset));
        cpu::out32(CONFIG_DATA, value);
    }
}

/// Finds the machine's devices and starts the ones that have drivers. The
/// system runs without any of them, so problems are only logged.
pub fn discover(info: &BootInfo, regions: &[MemoryRegion]) {
    let memory = FirmwareMemory { info, regions };
    match Tables::load(&memory, info.rsdp_phys) {
        Ok(tables) => use_tables(&tables),
        Err(_) if info.rsdp_phys == 0 => info!("acpi", "no ACPI 2.0 tables"),
        Err(error) => error!("acpi", "tables rejected: {error:?}"),
    }
    let functions = pci::scan(&Ports);
    info!("pci", "{} device functions", functions.len());
    for f in &functions {
        info!(
            "pci",
            "{} {:04x}:{:04x} {}",
            f.address,
            f.vendor,
            f.device,
            f.kind()
        );
    }

    match keyboard::init() {
        Ok(()) => info!("keyboard", "ready"),
        Err(problem) => error!("keyboard", "not available: {problem}"),
    }
    match virtio_block::init(&functions) {
        Ok(Some(sectors)) => info!("disk", "virtio, {} KiB, read-only", sectors / 2),
        Ok(None) => info!("disk", "no supported disk"),
        Err(problem) => error!("disk", "not available: {problem}"),
    }
}

fn use_tables(tables: &Tables) {
    info!(
        "acpi",
        "{} tables, {} rejected",
        tables.list.len(),
        tables.rejected
    );
    let Some(model) = tables.interrupts() else {
        error!("acpi", "no usable description of interrupt controllers");
        return;
    };
    info!(
        "acpi",
        "{} processor(s), of which 1 is used; {} I/O APIC(s), {} rerouted interrupts",
        model.processors,
        model.io_apics.len(),
        model.overrides.len()
    );
    // SAFETY: called once, with this machine's tables.
    if let Err(problem) = unsafe { ioapic::init(model) } {
        error!("acpi", "device interrupts are not available: {problem}");
    }
}
