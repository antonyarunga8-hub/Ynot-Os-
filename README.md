# Ynot OS

An independent operating system with its own boot loader and its own kernel. It is not a Linux distribution, an Android fork or a desktop theme.

**Status: early prototype.** The kernel boots in the QEMU emulator, handles exceptions and timer interrupts, manages its own memory, and runs isolated programs that exchange messages and share memory. It has simple drivers for a keyboard, a mouse, a read-only virtual disk, a virtual network card, a serial port, a timer and a basic screen. A service outside the kernel reads files and programs from a read-only volume. Another gets a network address, answers pings and carries UDP datagrams. A text console lists files, and runs and stops programs. A display service shows programs in windows, which can be moved and closed with the mouse. It has no writable storage, TCP or desktop yet, and it has never been run on physical hardware.

![A session at the Ynot OS console, captured from QEMU](docs/SNAPSHOTS/M04_NETWORK/screen.png)

![Three programs in windows on Ynot OS, captured from QEMU](docs/SNAPSHOTS/M05_WINDOWS/screen.png)

## Try it

Install the tools listed in the [build guide](docs/BUILD_GUIDE.md), then:

```sh
python tools/ynot.py run        # build and boot in a window
python tools/ynot.py ci         # everything CI checks
```

When the console appears, click in the window and type `help`. `draw paint` and `draw mandelbrot` open more windows. QEMU shows how to release the mouse and keyboard in its title bar.

> Do not write the image to a disk you care about, or boot it on a computer you depend on.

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
| `docs` | Architecture, decisions and evidence |

There are no third-party code dependencies. Directories are added when they have real contents.

## Documentation

- [Vision](docs/VISION.md) and [roadmap](docs/ROADMAP.md)
- [Architecture](docs/MASTER_ARCHITECTURE.md) and [kernel design](docs/KERNEL_DESIGN.md)
- [Security architecture and threat model](docs/SECURITY_ARCHITECTURE.md)
- [Hardware compatibility](docs/HARDWARE_COMPATIBILITY.md)
- [Testing strategy](docs/TESTING_STRATEGY.md)
- [Decision records](docs/DECISIONS/) and [milestone reviews](docs/REVIEWS/)
- [Contributing](CONTRIBUTING.md) and [reporting a vulnerability](SECURITY.md)

All rights are reserved for now; see [LICENSE](LICENSE).
