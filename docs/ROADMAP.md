# Roadmap

A milestone is complete only when it meets the [definition of done](../CONTRIBUTING.md#definition-of-done). There are no dates here, because we have no basis for honest ones yet.

| Milestone | Exit gate | State |
|---|---|---|
| M0 Foundation | Reproducible development environment | CI passes on GitHub. **Open:** branch protection is not set, no review |
| M1 Boot | Kernel boots in QEMU and produces diagnostics | Working in QEMU. **Open:** review and tag |
| M2 Kernel foundations | Memory and exception tests pass reliably | Working in QEMU: frames, page tables, heap, exceptions and timer. **Open:** review, merge and tag |
| M3 Processes | Isolated tasks run and communicate | Not started |
| M4 System services | Services run on virtual hardware | Not started |
| M5 Graphics and desktop | Interactive desktop | Not started |
| M6 Application ecosystem | Independently built applications install and run | Not started |
| M7 Universal architecture | ARM64 build and adaptive interface | Not started |
| M8 Security and ecosystem | Security review and end-to-end tests | Not started |
| M9 Public release | Reproducible release with verified claims | Not started |

## Next: M3

1. Kernel threads with their own guarded stacks, and context switching.
2. A preemptive scheduler driven by the timer.
3. User mode: separate address spaces, and a checked system-call boundary.
4. Basic message-passing IPC between processes.
5. An interrupt-safe lock, before anything shares data with an interrupt handler.

Before the first test on physical hardware, the direct map must stop covering device and reserved memory. See the limitations in the [kernel design](KERNEL_DESIGN.md#known-limitations).

## Open product decisions

| Decision | State |
|---|---|
| Final name, trademark and domain | "Ynot OS" is a working name |
| Licence | All rights reserved until an IP review ([ADR 0005](DECISIONS/0005-licence-holding-position.md)) |
| Community and commercial editions | Recommended in the blueprint, not decided |
