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
- Processes: programs that run in user mode, each in its own address space. One that faults is stopped without affecting anything else.
- System calls, a handle table for each process, and message channels between processes.
- A program archive in the boot image (boot protocol version 2), and the first programs: `init` and `echo`.
- A test image in which a hostile program attacks the release kernel.
- Device discovery: ACPI tables for processors and interrupt routing, and a list of PCI devices.
- PS/2 keyboard driver and read-only virtio disk driver, which programs use through channels.
- Device interrupts through the I/O APIC and MSI-X.
- Handles in messages, waiting for several channels at once, and sending without waiting.
- A read-only volume format with a checksum in every sector, and a file service that runs as an isolated program.
- Loading programs from the system volume. The boot image now holds only `init` and the file service.
- Stopping a program from outside, whatever it is doing.
- A text console: list and show files, run programs, and stop them with Ctrl+C.
- A sample program, `primes`.
- A [review of M4](docs/REVIEWS/M04.md), which found that networking was still missing.
- A common interface for PCI drivers, a virtio network driver, and time limits when waiting.
- A network service that runs as an isolated program: DHCP, ARP, IPv4, ping and UDP. The console has `network` and `ping`.
- Shared memory: programs can create it, and give each other the right to write it or only to read it.
- A display driver, and a display service that runs as an isolated program and puts the pictures of several programs on the screen. The console has `draw`.
- A sample program that draws, `mandelbrot`.
- A PS/2 mouse driver, and a pointer that the display service draws. Programs learn what it does on their own picture.
- A sample program that uses the mouse, `paint`.
- Windows with frames, titles and a cross, which the display service draws. The one in front gets the keys.
- The console has a window, runs several programs at once, and has `programs` and `stop`.
- A desktop that runs as an isolated program: a background, and tiles that start programs with the mouse. The list of programs is a file on the system volume.
- A logo family that `tools/brand.py` draws, with guidelines.
- Diagrams of the current and the proposed architecture, and documents about the API, applications, accessibility, other processors and releases.
- An archive of screenshots with their sources, and a check of images and links.
- Issue and pull request templates.
- Architecture documentation and decision records 0001 to 0021.

### Changed

- The boot tests wait until QEMU listens for commands. Before, those that type at the console could not run on Linux.
- `poll` takes a time limit.

### Security

- Programs cannot use vector, floating-point, protection-key or segment-base instructions, because the kernel does not save that state.
- Programs cannot claim the memory that the kernel may still need.
- The kernel image is no longer reachable through the writable direct map.
