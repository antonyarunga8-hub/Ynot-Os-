# Roadmap

A milestone is complete only when it meets the [definition of done](../CONTRIBUTING.md#definition-of-done). There are no dates here, because we have no basis for honest ones yet.

| Milestone | Exit gate | State |
|---|---|---|
| M0 Foundation | Reproducible development environment | CI passes on GitHub. **Open:** branch protection is not set |
| M1 Boot | Kernel boots in QEMU and produces diagnostics | Merged, working in QEMU. **Open:** tag |
| M2 Kernel foundations | Memory and exception tests pass reliably | Merged, working in QEMU. **Open:** tag |
| M3 Processes | Isolated tasks run and communicate | Working in QEMU: threads, isolated programs, system calls and channels. **Open:** review, merge and tag |
| M4 System services | Services run on virtual hardware | Started: keyboard and read-only disk drivers. No services yet |
| M5 Graphics and desktop | Interactive desktop | Not started |
| M6 Application ecosystem | Independently built applications install and run | Not started |
| M7 Universal architecture | ARM64 build and adaptive interface | Not started |
| M8 Security and ecosystem | Security review and end-to-end tests | Not started |
| M9 Public release | Reproducible release with verified claims | Not started |

## Next: the rest of M4

1. Passing handles in messages, so that a service can take on several clients.
2. A read-only filesystem service, running as an isolated program.
3. Loading programs from that filesystem instead of the boot archive.
4. Stopping a process from outside.
5. A simple text console, to use the keyboard for something.

Before the first test on physical hardware, the direct map must stop covering device and reserved memory. See the limitations in the [kernel design](KERNEL_DESIGN.md#known-limitations).

## Open product decisions

| Decision | State |
|---|---|
| Final name, trademark and domain | "Ynot OS" is a working name |
| Licence | All rights reserved until an IP review ([ADR 0005](DECISIONS/0005-licence-holding-position.md)) |
| Community and commercial editions | Recommended in the blueprint, not decided |
