# Changelog

## Unreleased (0.1.0)

### Added

- UEFI boot loader that maps the kernel with W^X permissions.
- Versioned boot protocol and strict ELF64 parser.
- x86-64 kernel: entry, serial and framebuffer logging, exception reporting, CPU identification, supervisor protections and panic handling.
- Physical frame allocator that rejects double and foreign frees.
- Deterministic GPT/FAT16 image builder.
- Boot and fault-injection tests in QEMU, reproducible-build check and CI workflow.
- Kernel-managed page tables: map, protect, unmap and large-page splitting.
- Kernel heap that detects double frees, invalid frees and overwritten free memory.
- Local APIC timer at 100 Hz, in both x2APIC and memory-mapped modes.
- Reclaim of the memory used by the boot loader.
- Kernel threads with guarded stacks, and a preemptive round-robin scheduler with blocking, sleeping and joining.
- Locks that are safe with preemption and with interrupts. Blocking while holding one is detected.
- Fault reports name the thread that was running.
- Architecture documentation and decision records 0001 to 0007.

### Security

- The kernel image is no longer reachable through the writable direct map.
