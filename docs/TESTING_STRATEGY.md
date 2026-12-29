# Testing strategy

Tests run the actual operating system. Compiling is not evidence that something works.

| Level | What it covers | Where |
|---|---|---|
| Unit | Portable logic, on the host | `boot/protocol`, `boot/elf`, `kernel/core`, `kernel/arch/x86_64/paging` |
| Randomised | Corrupted kernel headers; the frame allocator, page tables, heap and scheduling policy under random use | Same crates |
| Boot | The release kernel, repeated, with minimal and full CPU features, both APIC modes, and RAM above 4 GiB | `tools/ynot.py boot-test` |
| Fault injection | Twenty deliberate faults, each of which must be stopped and reported | Same |
| Stress | Every free frame is taken and overwritten, then the kernel must still work. This would expose memory reclaimed while still in use. Separately, 400 short-lived threads allocate, sleep and compute | Same |
| Loader rejection | Truncated and invalid kernels | Same |
| Reproducibility | Two builds in different directories give identical images | `tools/ynot.py repro` |

A boot test passes only if QEMU exits with the status the kernel chose **and** every expected message appears in the log. A hang, a reset or a missing message is a failure.

## Not covered yet

- Physical hardware of any kind.
- Coverage-guided fuzzing. The randomised tests use fixed seeds.
- Performance. There is nothing meaningful to measure yet.
- Firmware that returns an unusual memory map, or that fails during `ExitBootServices`.
- Reproducibility across different host operating systems.
