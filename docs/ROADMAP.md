# Roadmap

A milestone is complete only when it meets the [definition of done](../CONTRIBUTING.md#definition-of-done). There are no dates here, because we have no basis for honest ones yet.

| Milestone | Exit gate | State |
|---|---|---|
| M0 Foundation | Reproducible development environment | Built locally. **Open:** CI has never run, branch protection is not set, no review |
| M1 Boot | Kernel boots in QEMU and produces diagnostics | Working in QEMU. **Open:** review, commit and tag |
| M2 Kernel foundations | Memory and exception tests pass reliably | Started: exceptions and physical frames only |
| M3 Processes | Isolated tasks run and communicate | Not started |
| M4 System services | Services run on virtual hardware | Not started |
| M5 Graphics and desktop | Interactive desktop | Not started |
| M6 Application ecosystem | Independently built applications install and run | Not started |
| M7 Universal architecture | ARM64 build and adaptive interface | Not started |
| M8 Security and ecosystem | Security review and end-to-end tests | Not started |
| M9 Public release | Reproducible release with verified claims | Not started |

## Next: the rest of M2

1. Page-table management in the kernel: map, unmap, change permissions.
2. Remove the writable alias of the kernel image in the direct map.
3. Kernel heap, with tests for exhaustion and corruption.
4. Interrupt controller and timer, which M3's scheduler needs.
5. Reclaim loader memory.

## Open product decisions

| Decision | State |
|---|---|
| Final name, trademark and domain | "Ynot OS" is a working name |
| Licence | All rights reserved until an IP review ([ADR 0005](DECISIONS/0005-licence-holding-position.md)) |
| Community and commercial editions | Recommended in the blueprint, not decided |
