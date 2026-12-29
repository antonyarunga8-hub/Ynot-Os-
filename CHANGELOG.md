# Changelog

## Unreleased (0.1.0)

### Added

- UEFI boot loader that maps the kernel with W^X permissions.
- Versioned boot protocol and strict ELF64 parser.
- x86-64 kernel: entry, serial and framebuffer logging, exception reporting, CPU identification, supervisor protections and panic handling.
- Physical frame allocator that rejects double and foreign frees.
- Deterministic GPT/FAT16 image builder.
- Boot and fault-injection tests in QEMU, reproducible-build check and CI workflow.
- Architecture documentation and decision records 0001 to 0005.
