# Kernel design

## Virtual address space (x86-64, four-level paging)

| Range | Use | Permissions |
|---|---|---|
| `0x0000_0000_0000_0000` and up | Nothing. Reserved for user processes | Unmapped |
| `0xFFFF_8000_0000_0000` + physical address | Direct map of physical memory, without the kernel image | Read, write, no execute |
| `0xFFFF_C000_0000_0000` and up | Device registers, uncached, with unmapped gaps | Read, write, no execute |
| `0xFFFF_D000_0000_0000`, 64 MiB at most | Kernel heap | Read, write, no execute |
| `0xFFFF_E000_0000_0000` | One scratch page for tests | As tested |
| `0xFFFF_F000_0000_0000` and up | Thread stacks: 32 KiB each, with 32 KiB unmapped below | Read, write, no execute |
| `0xFFFF_FFFF_8000_0000` and up | Kernel image, 4 KiB pages | Per segment, never both writable and executable |

The direct map covers at least 4 GiB and at most 512 GiB. Memory beyond that is ignored.

## Subsystems

### Boot hand-off (`boot/protocol`)

- **Invariant:** the kernel uses no field before `BootInfo::validate` succeeds.
- **Failure:** a mismatch is a panic on the serial port.

### Exceptions (`exceptions.rs`, `gdt.rs`)

- All 256 vectors have handlers. An interrupt nobody expects is reported and stops the kernel.
- Double fault, non-maskable interrupt and machine check each have their own stack, so they are reported even when the current stack is unusable.
- **Invariant:** only breakpoints and expected interrupts return. Everything else reports the registers and halts.

### Logging (`log.rs`)

- **Invariant:** logging never waits for a lock. If a fault interrupts a log write, the report goes to serial only.
- Serial output polls a bounded number of times, so broken hardware can slow the kernel but not hang it.

### Physical memory (`frames.rs`, `memory.rs`)

- Two bitmaps record which frames the allocator owns and which are in use.
- **Invariant:** a frame is handed out at most once until it is freed. A double free, or a free of memory that was never owned, returns an error and changes nothing.
- Memory below 1 MiB is never used.
- Allocation is a linear bitmap scan from a hint. That is adequate now and will be revisited when there is a workload to measure.

### Page tables (`paging/`, `paging.rs`)

- The kernel copies the loader's tables into its own memory at boot, then edits only its copies.
- **Invariant:** no page is ever writable and executable. The mapper refuses such a request.
- **Invariant:** a page is mapped at most once until it is unmapped. Remapping silently is an error.
- 2 MiB pages are split when part of one must change.
- Every unmap or permission change flushes the stale translation.

### Heap (`heap.rs`)

- First fit over an address-sorted free list. It grows by mapping frames, up to 64 MiB.
- Double frees, invalid frees and overwritten free-list nodes are detected and cause a panic, because continuing would spread the damage. Running out of memory is an ordinary error for callers that can handle it.
- Detection covers the first 24 bytes of a free block. A stray write further in is not noticed.

### Interrupts and timer (`interrupts.rs`)

- The local APIC timer runs at 100 Hz, calibrated at boot against the legacy PC timer. x2APIC mode is used where the processor has it.
- **Invariant:** interrupt handlers allocate nothing, and take only locks that mask interrupts.

### Threads (`scheduler.rs`, `thread.rs`, `stack.rs`)

- Round robin, with a 10 ms time slice. The policy is portable and tested on the host; only the switch itself is architecture code.
- A thread is ready, running, blocked, sleeping or exited. An idle thread runs when no other can.
- **Invariant:** a ready thread is in the queue exactly once. The timer handler never allocates, because the queue always has room for every thread.
- **Invariant:** a wake is never lost. Waking a thread that is still awake makes its next block return at once, so callers wait in a loop.
- Exited threads are released by a reaper thread, because a thread cannot free the stack it is standing on.
- The kernel uses no floating-point or vector registers, so a switch does not save any. User mode will need that.
- A panic in any kernel thread stops the system. Kernel threads are not isolated from each other.

### Locks (`sync.rs`)

| Lock | While held | Use |
|---|---|---|
| `KernelLock` | No preemption | Everything, unless an interrupt handler needs the data |
| `InterruptLock` | No preemption, no interrupts | Data shared with interrupt handlers. Hold briefly |

- **Invariant:** no thread blocks while holding a lock. Trying to is a panic.
- Take locks in this order: scheduler, stacks, heap, address space, frames.

## Known limitations

- One processor. The locks rely on that for never being contended, and need review before a second one is started.
- Every thread has the same priority, and waking sleepers takes time proportional to the number of threads.
- Empty page tables are not freed, and the heap never shrinks.
- The timer needs the legacy PC timer for calibration. Some recent machines may not have a working one.
- The direct map covers device memory and reserved ranges with ordinary cache attributes and relies on firmware's MTRR settings. That is fine in QEMU but must be revisited before testing on real hardware.
- ACPI tables are kept but not read, so their memory is not reclaimed.
- Processors that start in five-level paging mode are refused.
