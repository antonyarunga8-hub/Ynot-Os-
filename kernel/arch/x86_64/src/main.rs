//! Ynot OS kernel, x86-64 entry and boot sequence.
#![no_std]
#![no_main]

mod cpu;
mod exceptions;
#[cfg(feature = "fault-injection")]
mod faults;
mod framebuffer;
mod gdt;
mod log;
mod memory;
mod qemu;
mod serial;

use core::arch::global_asm;
use core::slice;
use ynot_boot_protocol::{BootInfo, MemoryKind, MemoryRegion};
use ynot_kernel_core::cmdline::CommandLine;

// The loader enters here with the BootInfo address in RDI and no usable stack.
global_asm!(
    r#"
.section .text.entry, "ax"
.global _start
_start:
    cli
    cld
    lea rsp, [rip + __stack_top]
    xor ebp, ebp
    call {main}
    ud2
"#,
    main = sym kernel_main,
);

extern "C" fn kernel_main(info: *const BootInfo) -> ! {
    log::init_serial();
    // SAFETY: the loader passes a pointer to a BootInfo that is mapped for the
    // life of the kernel and that nothing modifies.
    let info = unsafe { &*info };
    if let Err(error) = info.validate() {
        panic!("boot information rejected: {error:?}");
    }
    // SAFETY: validated above; the loader initialised both arrays with these
    // lengths inside the direct map.
    let (regions, cmdline) = unsafe {
        (
            slice::from_raw_parts(
                (info.direct_map_base + info.regions_phys) as *const MemoryRegion,
                info.regions_len as usize,
            ),
            slice::from_raw_parts(
                (info.direct_map_base + info.cmdline_phys) as *const u8,
                info.cmdline_len as usize,
            ),
        )
    };
    let cmdline = CommandLine::new(core::str::from_utf8(cmdline).unwrap_or(""));
    qemu::configure(&cmdline);
    // SAFETY: called once, with the loader's BootInfo.
    unsafe { log::init_screen(info) };

    info!(
        "boot",
        "Ynot OS kernel {} (x86-64)",
        env!("CARGO_PKG_VERSION")
    );
    info!("boot", "command line: '{}'", cmdline.as_str());

    let processor = cpu::Processor::identify();
    info!("cpu", "{processor}");
    // SAFETY: called once each, in this order, with interrupts masked.
    unsafe {
        gdt::init();
        exceptions::init();
    }
    assert!(exceptions::self_test(), "exception self-test failed");
    info!("cpu", "exception handling self-test passed");
    info!("cpu", "protections: {}", processor.enable_protections());

    boot_memory(info, regions);

    match info.rsdp_phys {
        0 => info!("acpi", "no ACPI 2.0 root pointer"),
        address => info!("acpi", "root pointer at {address:#x} (not parsed yet)"),
    }
    let fb = &info.framebuffer;
    if fb.is_usable() {
        info!(
            "video",
            "framebuffer {}x{} at {:#x}", fb.width, fb.height, fb.phys
        );
    } else {
        info!("video", "no framebuffer, serial output only");
    }

    #[cfg(feature = "fault-injection")]
    if let Some(name) = cmdline.get("fault") {
        faults::inject(name, info);
        qemu::exit_if_requested(qemu::Outcome::Success);
    }

    info!("boot", "boot sequence complete");
    qemu::exit_if_requested(qemu::Outcome::Success);
    info!("boot", "no scheduler yet: processor idle");
    cpu::halt()
}

fn boot_memory(info: &BootInfo, regions: &[MemoryRegion]) {
    // SAFETY: the kernel runs entirely in the upper half by now.
    unsafe { memory::drop_identity_map(info) };
    info!("memory", "lower half unmapped");

    for kind in [
        MemoryKind::USABLE,
        MemoryKind::LOADER,
        MemoryKind::ACPI_RECLAIMABLE,
        MemoryKind::ACPI_NVS,
        MemoryKind::FIRMWARE_RUNTIME,
    ] {
        let matching = regions.iter().filter(|r| r.kind == kind);
        let (count, bytes) = matching.fold((0, 0), |(n, b), r| (n + 1, b + r.len));
        info!(
            "memory",
            "{:>8} KiB {} in {count} region(s)",
            bytes / 1024,
            kind.name()
        );
    }
    info!(
        "memory",
        "kernel image {} KiB at physical {:#x}",
        info.kernel_phys_size / 1024,
        info.kernel_phys_base
    );
    // SAFETY: called once each, in order, with the loader's data.
    let result = unsafe {
        memory::init(info, regions).and_then(|summary| {
            info!(
                "memory",
                "frame allocator manages {} frames of 4 KiB", summary.stats.managed
            );
            info!("memory", "highest usable address {:#x}", summary.top);
            memory::self_test(info, summary.top)
        })
    };
    match result {
        Ok(count) => info!("memory", "frame self-test passed ({count} frames)"),
        Err(error) => panic!("memory: {error}"),
    }
}

#[panic_handler]
fn panic(panic: &core::panic::PanicInfo<'_>) -> ! {
    match panic.location() {
        Some(l) => error!("panic", "KERNEL PANIC at {}:{}", l.file(), l.line()),
        None => error!("panic", "KERNEL PANIC"),
    }
    error!("panic", "{}", panic.message());
    error!("panic", "system halted");
    qemu::exit_if_requested(qemu::Outcome::Failure);
    cpu::halt()
}
