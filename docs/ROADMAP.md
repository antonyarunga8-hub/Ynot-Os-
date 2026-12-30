# Roadmap

A milestone is complete only when it meets the [definition of done](../CONTRIBUTING.md#definition-of-done). There are no dates here, because we have no basis for honest ones yet.

| Milestone | Exit gate | State |
|---|---|---|
| M0 Foundation | Reproducible development environment | CI passes on GitHub. **Open:** branch protection is not set |
| M1 Boot | Kernel boots in QEMU and produces diagnostics | Merged, working in QEMU. **Open:** tag |
| M2 Kernel foundations | Memory and exception tests pass reliably | Merged, working in QEMU. **Open:** tag |
| M3 Processes | Isolated tasks run and communicate | Merged, working in QEMU: threads, isolated programs, system calls and channels. **Open:** tag |
| M4 System services | Services run on virtual hardware | Every part works in QEMU: keyboard, read-only disk and network drivers, isolated file and network services, programs loaded from disk, and a text console. **Open:** merge, a CI run on GitHub, tag. See the [review](REVIEWS/M04.md) |
| M5 Graphics and desktop | Interactive desktop | Not started |
| M6 Application ecosystem | Independently built applications install and run | Not started |
| M7 Universal architecture | ARM64 build and adaptive interface | Not started |
| M8 Security and ecosystem | Security review and end-to-end tests | Not started |
| M9 Public release | Reproducible release with verified claims | Not started |

## Next: finishing M4, then M5

The work on M4 needs to be merged and to pass CI. M5 then starts with a decision on how programs share memory, which drawing windows needs and larger network packets would use.

Writable storage needs its own [decision](DECISIONS/0011-read-only-volumes.md#consequences), and is recommended before M6.

Before the first test on physical hardware, the direct map must stop covering device and reserved memory. See the limitations in the [kernel design](KERNEL_DESIGN.md#known-limitations).

## Open product decisions

| Decision | State |
|---|---|
| Final name, trademark and domain | "Ynot OS" is a working name |
| Licence | All rights reserved until an IP review ([ADR 0005](DECISIONS/0005-licence-holding-position.md)) |
| Community and commercial editions | Recommended in the blueprint, not decided |
