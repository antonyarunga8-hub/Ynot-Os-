# Cross-platform architecture

**State: one processor architecture is implemented, in one emulator.** Everything else here is planned, and nothing has run on physical hardware. See [hardware compatibility](HARDWARE_COMPATIBILITY.md).

| Target | State |
|---|---|
| x86-64 with UEFI | Implemented, tested in QEMU |
| ARM64 | Planned (M7) |
| RISC-V | Research required |
| Desktops and laptops | In progress, as far as QEMU can show it |
| Tablets and phones | Planned (M7). Blocked: no touch, no power management, no ARM64 |

## What is shared, and what is not

| Part | Depends on the processor |
|---|---|
| `kernel/core`, `text`, `user/fs`, `user/net`, `user/display`, `user/desktop`, `user/console` | No. They are also tested on the host |
| `abi` | Only how a call is made. The messages do not |
| `boot/protocol` | The format no, its contents yes |
| `user/programs` | Not in their source. They are built for one processor |
| `kernel/arch/x86_64`, `boot/uefi` | Yes |

A new processor gets its own `kernel/arch/<cpu>` and its own kernel binary. One binary will not run everywhere. The border between the two halves of the kernel is a crate border today. It becomes a formal interface during the ARM64 port, when a second implementation shows what it needs. See the [master architecture](MASTER_ARCHITECTURE.md#structure).

## Kinds of devices

Services, rights and programs are meant to be the same on every device, with interaction designed for each. Only a display service with windows, a mouse and a keyboard exists. How windows should behave on a small screen is not designed yet.
