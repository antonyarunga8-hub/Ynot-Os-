//! Ynot OS kernel, x86-64 entry and boot sequence.
#![no_std]
#![no_main]

extern crate alloc;

mod claim;
mod cpu;
mod devices;
mod display;
mod exceptions;
#[cfg(feature = "fault-injection")]
mod faults;
mod framebuffer;
mod gdt;
mod heap;
mod interrupts;
mod ioapic;
mod keyboard;
mod log;
mod memory;
mod mouse;
mod paging;
mod process;
mod ps2;
mod qemu;
mod screen;
mod serial;
mod shared_memory;
mod stack;
mod sync;
mod syscall;
mod thread;
mod thread_tests;
mod user_space;
mod virtio;
mod virtio_block;
mod virtio_net;

use alloc::string::String;
use alloc::vec::Vec;
use core::arch::global_asm;
use core::slice;
use ynot_abi::ExitStatus;
use ynot_boot_protocol::{BootInfo, MemoryKind, MemoryRegion};
use ynot_kernel_core::archive::Archive;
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
    // SAFETY: validated above; the loader initialised all three arrays with these
    // lengths inside the direct map.
    let (regions, cmdline, programs) = unsafe {
        (
            slice::from_raw_parts(
                (info.direct_map_base + info.regions_phys) as *const MemoryRegion,
                info.regions_len as usize,
            ),
            slice::from_raw_parts(
                (info.direct_map_base + info.cmdline_phys) as *const u8,
                info.cmdline_len as usize,
            ),
            slice::from_raw_parts(
                (info.direct_map_base + info.programs_phys) as *const u8,
                info.programs_len as usize,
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

    // From here on, use copies: the originals are in loader memory, which is
    // about to be reused.
    let info = &{ *info };
    let command_text = String::from(cmdline.as_str());
    let cmdline = CommandLine::new(&command_text);
    let regions = &Vec::from(regions)[..];
    let programs: &'static [u8] = Vec::from(programs).leak();
    // SAFETY: the page tables were relocated by `boot_memory`, and the four
    // bindings above shadow every reference into loader memory.
    let reclaimed = unsafe { memory::reclaim_loader(info, regions) };
    info!("memory", "reclaimed {} KiB from the loader", reclaimed * 4);

    // SAFETY: called once; exception handling and paging are running.
    match unsafe { interrupts::init(&processor) } {
        Ok(timer) => info!("timer", "{timer}"),
        Err(error) => panic!("timer: {error}"),
    }
    match interrupts::self_test() {
        Ok(ticks) => info!("timer", "interrupt self-test passed ({ticks} ticks)"),
        Err(error) => panic!("timer: {error}"),
    }

    // SAFETY: called once, with everything it needs running.
    unsafe { thread::init() }.expect("memory for the first threads");
    match thread_tests::run() {
        Ok(()) => info!("thread", "scheduler self-test passed"),
        Err(error) => panic!("threads: {error}"),
    }

    devices::discover(info, regions);
    let fb = &info.framebuffer;
    if fb.is_usable() {
        info!(
            "video",
            "framebuffer {}x{} at {:#x}", fb.width, fb.height, fb.phys
        );
    } else {
        info!("video", "no framebuffer, serial output only");
    }

    match Archive::parse(programs) {
        Ok(archive) => process::install(archive),
        Err(error) => panic!("program archive rejected: {error:?}"),
    }
    match process::run_init() {
        Ok(ExitStatus::Exited(0)) => info!("process", "init finished"),
        Ok(status) => panic!("init failed: {status:?}"),
        Err(error) => panic!("init could not start: {error:?}"),
    }

    let memory = memory::stats();
    info!(
        "memory",
        "{} of {} frames free", memory.free, memory.managed
    );

    if let Some(name) = cmdline.get("fault") {
        #[cfg(feature = "fault-injection")]
        faults::inject(name, info);
        #[cfg(not(feature = "fault-injection"))]
        info!("boot", "ignoring fault={name}: not a fault-injection build");
    }
    #[cfg(feature = "fault-injection")]
    if cmdline.get("stress") == Some("processes") {
        match faults::repeat_init() {
            Ok(count) => info!("process", "stress test passed ({count} runs)"),
            Err(error) => panic!("stress test: {error}"),
        }
    }
    #[cfg(feature = "fault-injection")]
    if cmdline.get("stress") == Some("threads") {
        match thread_tests::stress() {
            Ok(count) => info!("thread", "stress test passed ({count} threads)"),
            Err(error) => panic!("stress test: {error}"),
        }
    }
    #[cfg(feature = "fault-injection")]
    if cmdline.get("stress") == Some("memory") {
        match faults::exhaust_memory(info) {
            Ok(count) => info!("memory", "stress test passed ({count} frames)"),
            Err(error) => panic!("stress test: {error}"),
        }
    }

    info!("boot", "boot sequence complete");
    qemu::exit_if_requested(qemu::Outcome::Success);
    info!("boot", "every program has ended: processor idle");
    loop {
        thread::block();
    }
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

    // SAFETY: called once, now that frames can be allocated.
    if let Err(error) = unsafe { paging::init(info) } {
        panic!("page tables: {error:?}");
    }
    info!(
        "memory",
        "page tables relocated, kernel image removed from the direct map"
    );
    match paging::self_test(info) {
        Ok(()) => info!("memory", "page-table self-test passed"),
        Err(error) => panic!("page tables: {error}"),
    }
    match heap::self_test() {
        Ok(heap) => info!(
            "memory",
            "heap self-test passed ({} KiB mapped)",
            heap.size / 1024
        ),
        Err(error) => panic!("heap: {error}"),
    }
}

#[panic_handler]
fn panic(panic: &core::panic::PanicInfo<'_>) -> ! {
    // Nothing else may run once the kernel's state is in doubt.
    cpu::disable_interrupts();
    log::reclaim_screen();
    match panic.location() {
        Some(l) => error!("panic", "KERNEL PANIC at {}:{}", l.file(), l.line()),
        None => error!("panic", "KERNEL PANIC"),
    }
    if let Some(name) = thread::current_name() {
        error!("panic", "in thread '{name}'");
    }
    error!("panic", "{}", panic.message());
    error!("panic", "system halted");
    qemu::exit_if_requested(qemu::Outcome::Failure);
    cpu::halt()
}
