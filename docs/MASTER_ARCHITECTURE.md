# Master architecture

Only the lower layers exist today. The right-hand column is the honest state of each one. Diagrams show the [current](DIAGRAMS/CURRENT.md) and the [proposed](DIAGRAMS/PROPOSED.md) architecture.

| Layer | Responsibility | State |
|---|---|---|
| Experience | Desktop, tablet and mobile shells, accessibility | A desktop that starts programs with the mouse (M5). The rest is not started (M7) |
| Application platform | Runtime, SDK, packages, permissions | Not started (M6) |
| System services | Files, network, audio, display, input, power, identity | Read-only files, basic networking and a text console (M4), and a display service with windows and a mouse pointer (M5). The rest is not started |
| Kernel | Memory, scheduling, processes, IPC, drivers | Boot, exceptions, memory management, timer, threads, processes, channels, shared memory, device discovery, keyboard, mouse, disk, network and screen drivers |
| Architecture layer | CPU-specific entry, paging, interrupts | x86-64 only |
| Boot loader | Load, map and enter the kernel | Working on UEFI |

## Structure

```
boot/uefi ──uses──► boot/elf
    │
    ├──uses──► boot/protocol ◄──uses── kernel/arch/x86_64 ──uses──► kernel/core
    └──enters at run time──────────────────────►┘ ──uses──► kernel/arch/x86_64/paging, boot/elf
                                                 │
 user/fs, user/net, user/console, user/desktop, user/display ◄── user/programs ──► abi

 text ◄── kernel/arch/x86_64, user/display, user/programs
```

- `kernel/core` contains no hardware access and no architecture-specific code. It runs, and is tested, on the host.
- `kernel/arch/<cpu>` owns everything that depends on the processor. A new processor gets a sibling directory and its own kernel binary. One binary will not run everywhere.
- `boot/protocol` is the only contract between the loader and the kernel, and `abi` the only one between programs and the kernel.

The boundary between `core` and `arch` is currently a crate boundary, not a formal trait. A trait drawn up before a second architecture exists would be guesswork, so it will be extracted during the ARM64 port.

## Kernel style

A modular monolithic kernel, as set out in [ADR 0001](DECISIONS/0001-modular-monolithic-kernel.md). Subsystems talk through narrow interfaces, so that drivers and services can move into isolated processes later.

## Boot sequence

1. Firmware starts `\EFI\BOOT\BOOTX64.EFI`.
2. The loader checks the processor, then reads `KERNEL.ELF`, `PROGRAMS.BIN` and `CMDLINE.TXT` from `\YNOT`.
3. It validates the kernel, copies it to fresh memory and builds new page tables.
4. It leaves boot services, records the final memory map and enters the kernel with interrupts masked.
5. The kernel validates the hand-off, sets up logging and exception handling, and tests both.
6. It removes the temporary low mapping, starts the frame allocator and tests it.
7. It moves the page tables into its own memory, removes the writable alias of its image, then tests paging and the heap.
8. It copies what it needs from the loader and reclaims the rest.
9. It calibrates the timer, enables interrupts and checks that ticks arrive.
10. It starts the scheduler and tests it.
11. It reads the ACPI tables and lists the PCI devices, then starts the keyboard, mouse, disk and network drivers.
12. It starts `init`, the first program, and waits for it to end. `init` starts the file service, shows what is on the system volume, checks that it can load a program, and starts the network service, the display service and the console. When the console ends, `init` ends too, and the system idles.
