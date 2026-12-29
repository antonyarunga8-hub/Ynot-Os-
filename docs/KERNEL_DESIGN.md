# Kernel design

## Virtual address space (x86-64, four-level paging)

| Range | Use | Permissions |
|---|---|---|
| `0x0000_0000_0000_0000` and up | Nothing. Reserved for user processes | Unmapped |
| `0xFFFF_8000_0000_0000` + physical address | Direct map of physical memory, 2 MiB pages | Read, write, no execute |
| `0xFFFF_FFFF_8000_0000` and up | Kernel image, 4 KiB pages | Per segment, never both writable and executable |

The direct map covers at least 4 GiB and at most 512 GiB. Memory beyond that is ignored.

## Subsystems

### Boot hand-off (`boot/protocol`)

- **Invariant:** the kernel uses no field before `BootInfo::validate` succeeds.
- **Failure:** a mismatch is a panic on the serial port.

### Exceptions (`exceptions.rs`, `gdt.rs`)

- All 32 architectural vectors have handlers.
- Double fault, non-maskable interrupt and machine check each have their own stack, so they are reported even when the current stack is unusable.
- **Invariant:** only the breakpoint exception returns. Everything else reports the registers and halts.

### Logging (`log.rs`)

- **Invariant:** logging never waits for a lock. If a fault interrupts a log write, the report goes to serial only.
- Serial output polls a bounded number of times, so broken hardware can slow the kernel but not hang it.

### Physical memory (`frames.rs`, `memory.rs`)

- Two bitmaps record which frames the allocator owns and which are in use.
- **Invariant:** a frame is handed out at most once until it is freed. A double free, or a free of memory that was never owned, returns an error and changes nothing.
- Memory below 1 MiB is never used.
- Allocation is a linear bitmap scan from a hint. That is adequate now and will be revisited when there is a workload to measure.

## Known limitations

- One processor. Interrupts are never enabled, and there is no timer.
- No kernel heap, and no way to change mappings after boot. Both belong to M2.
- The kernel's own pages are also reachable, writable but not executable, through the direct map. M2 should remove that alias.
- The direct map covers device memory and reserved ranges with ordinary cache attributes and relies on firmware's MTRR settings. That is fine in QEMU but must be revisited before testing on real hardware.
- Loader memory (about 0.5 MiB) is not reclaimed.
- Processors that start in five-level paging mode are refused.
