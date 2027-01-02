<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="assets/branding/logo/ynot-os-horizontal-on-dark.svg">
    <img src="assets/branding/logo/ynot-os-horizontal-on-light.svg" alt="Ynot OS" width="420">
  </picture>
</p>

<p align="center">
  An independent operating system with its own boot loader and its own kernel, written in Rust.
</p>

<p align="center">
  <a href="https://github.com/antonyarunga8-hub/Ynot-Os-/actions/workflows/ci.yml"><img src="https://github.com/antonyarunga8-hub/Ynot-Os-/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
</p>

> **Early prototype.** It runs in the QEMU emulator and has never been run on physical hardware. It has no writable storage yet. Do not use it to protect anything.

![The desktop of Ynot OS with two tiles, the console, a picture of the Mandelbrot set and a paint program, captured from QEMU](docs/SNAPSHOTS/M05_DESKTOP/screen.png)

*A real capture of the running system. [How it was made](docs/SNAPSHOTS/M05_DESKTOP/README.md), and [more captures](assets/system-snapshots/README.md).*

## Vision

One family of operating systems for desktops, laptops, tablets and phones, with interaction designed for each, and built around ownership by its users, privacy and accessibility. That is the goal. The [vision](docs/VISION.md) explains it, and the rest of this page says what exists.

## What makes it independent

- The boot loader, the kernel, the services, the window system and even the font are written in this repository.
- It is not a Linux distribution, an Android fork or a theme, and contains no code from another operating system.
- There are no third-party code dependencies. It uses open specifications, such as UEFI, ACPI and virtio, and the Rust compiler.

## Principles

- **A program can only use what it was given.** Rights are handles, and there is no other way to get them.
- **Services live outside the kernel.** Files, the network and the display are ordinary isolated programs.
- **A claim needs a test.** Protections are tested by attacking them, and every screenshot is real.
- **Decisions are written down**, with their alternatives, in [decision records](docs/DECISIONS/).

## State

| Part | State |
|---|---|
| UEFI boot, exceptions, memory, timer | Implemented |
| Threads, isolated programs, system calls, channels, shared memory | Implemented |
| Keyboard, mouse, framebuffer, virtio disk (read-only), virtio network card | Implemented, in QEMU only |
| File service on a read-only volume, programs loaded from it | Implemented |
| Network: DHCP, ping, UDP | Implemented |
| Console, and programs in windows | Implemented |
| Desktop: background, starting programs with the mouse | Implemented |
| Writable storage, TCP, applications and packages | Planned |
| ARM64, tablets and phones | Planned |
| Signed updates, verified boot, encryption | Planned |
| RISC-V, AI on the device, optional cloud services | Research required |

Milestones M0 to M4 are merged, and M5, graphics and desktop, is in progress. See the [roadmap](docs/ROADMAP.md).

## Architecture

```mermaid
flowchart TB
    subgraph user["User mode: every box is an isolated program"]
        console[Console] & apps["Paint, mandelbrot, ..."]
        files[File service] & network[Network service] & display[Display service]
    end
    subgraph kernel["Kernel"]
        ipc["System calls, handles, channels, shared memory"]
        core["Memory, scheduler, processes"]
        drivers["Drivers"]
    end
    apps & console <--> display
    console <--> files & network
    user --> ipc
    ipc --- core & drivers
    loader[UEFI boot loader] --> kernel
```

The kernel is modular and monolithic: drivers run inside it, and services outside. More in the [current architecture](docs/DIAGRAMS/CURRENT.md), the [kernel design](docs/KERNEL_DESIGN.md) and, for ideas that do not exist yet, the [proposed architecture](docs/DIAGRAMS/PROPOSED.md).

## Hardware

| | |
|---|---|
| x86-64 with UEFI, in QEMU | Works |
| Any physical computer | **Never tested** |
| ARM64, RISC-V | Not started |

Details are in [hardware compatibility](docs/HARDWARE_COMPATIBILITY.md).

## Try it

You need Rust, Python 3.10 or later and QEMU 9 or later with UEFI firmware. The [build guide](docs/BUILD_GUIDE.md) says how to install them on Windows and Ubuntu. Then:

```sh
python tools/ynot.py run        # build and boot in a window
```

When the console appears, click in the window and type `help`. `draw paint` and `draw mandelbrot` open more windows. QEMU shows how to release the mouse and keyboard in its title bar.

> Do not write the image to a disk you care about, or boot it on a computer you depend on.

## Test it

```sh
python tools/ynot.py check      # formatting, lints, unit tests, documentation
python tools/ynot.py boot-test  # boots the system again and again, and attacks it
python tools/ynot.py ci         # both, and that builds are reproducible
```

The [testing strategy](docs/TESTING_STRATEGY.md) says what is covered, and what is not.

## Security

Programs run in their own address spaces, memory is never both writable and executable, and a boot test tries to break each protection. There is no verified boot, no encryption, no login and no protection against malicious hardware. The [security architecture](docs/SECURITY_ARCHITECTURE.md) lists both sides. Please report problems [privately](SECURITY.md).

## Known limitations

- One processor, one thread for each program, and fixed limits on processes, handles and memory.
- Nothing can be saved.
- No TCP, names or IPv6, and programs started from the console cannot use the network.
- Windows have a fixed size. Text is ASCII, and the keyboard has the US layout.
- The system calls are not stable.

The [kernel design](docs/KERNEL_DESIGN.md#known-limitations) has the full list.

## Layout

| Path | Contents |
|---|---|
| `boot/uefi` | UEFI boot loader |
| `boot/protocol` | Versioned loader-to-kernel contract |
| `boot/elf` | Strict parser for the kernel and for programs |
| `abi` | System call contract between programs and the kernel |
| `text` | Font and text drawing, for the kernel and for programs |
| `kernel/core` | Portable kernel logic, tested on the host |
| `kernel/arch/x86_64` | x86-64 kernel: entry, exceptions, memory, timer, devices |
| `kernel/arch/x86_64/paging` | Page-table logic, tested on the host |
| `user/runtime`, `user/programs` | Runtime library for programs, and the programs themselves |
| `user/fs`, `user/net`, `user/console`, `user/display` | Volume reader, network protocols, line editing and commands of the console, and window and pointer logic of the display, tested on the host |
| `system` | Files on the system volume, which also holds programs |
| `tools` | Build, image, emulator and test tooling (Python standard library only) |
| `assets` | [Logo family](assets/branding/BRAND_GUIDELINES.md) and [captures of the system](assets/system-snapshots/README.md) |
| `docs` | Architecture, decisions and evidence |

It is written in Rust, with assembly where the processor needs it, and Python for tools. Directories are added when they have real contents.

## Documentation

- [Vision](docs/VISION.md), [roadmap](docs/ROADMAP.md) and [release plan](docs/RELEASE_PLAN.md)
- [Architecture](docs/MASTER_ARCHITECTURE.md), [diagrams](docs/DIAGRAMS/README.md) and [kernel design](docs/KERNEL_DESIGN.md)
- [API specification](docs/API_SPECIFICATION.md) and [application platform](docs/APPLICATION_PLATFORM.md)
- [Security architecture and threat model](docs/SECURITY_ARCHITECTURE.md)
- [Hardware compatibility](docs/HARDWARE_COMPATIBILITY.md) and [cross-platform architecture](docs/CROSS_PLATFORM_ARCHITECTURE.md)
- [Accessibility](docs/ACCESSIBILITY.md)
- [Testing strategy](docs/TESTING_STRATEGY.md)
- [Decision records](docs/DECISIONS/) and [milestone reviews](docs/REVIEWS/)

## Contributing and contact

Read [CONTRIBUTING.md](CONTRIBUTING.md), and use the [issues](https://github.com/antonyarunga8-hub/Ynot-Os-/issues) for problems and proposals. Security problems have [their own way](SECURITY.md).

## Licence

All rights are reserved for now, until a review of the intellectual property ([ADR 0005](docs/DECISIONS/0005-licence-holding-position.md)). See [LICENSE](LICENSE). The source can be read here, but not reused.
