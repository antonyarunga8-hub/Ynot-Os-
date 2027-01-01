# Build guide

## Tools

| Tool | Version | Notes |
|---|---|---|
| Rust | 1.101.0 | Pinned in `rust-toolchain.toml`. `rustup` installs it, and the bare-metal targets, automatically |
| Host linker | Any | Only for host unit tests. On Windows, the Visual Studio C++ Build Tools |
| Python | 3.10 or later | Standard library only |
| QEMU | 9.0 or later | Earlier versions cannot emulate x2APIC, which a boot test needs. Must include the edk2 UEFI firmware |

Windows:

```powershell
winget install Rustlang.Rustup
winget install SoftwareFreedomConservancy.QEMU
```

Ubuntu 26.04, as used by CI:

```sh
sudo apt-get install qemu-system-x86 ovmf
```

`tools/ynot.py` finds Cargo in `~/.cargo/bin` and QEMU in `C:\Program Files\qemu`, even when they are not on `PATH`.

## Commands

| Command | Result |
|---|---|
| `python tools/ynot.py build` | `build/ynot-os-x86_64.img`, a bootable GPT disk image, and `build/ynot-system.vol`, a volume with the files under `system/` and the programs |
| `python tools/ynot.py run` | Builds and boots both in a QEMU window, with the kernel log in the terminal. The system gets a private address behind QEMU, and can reach other machines through your computer, as any program on it can |
| `python tools/ynot.py check` | Formatting, lints, unit tests, images and the links in documents |
| `python tools/ynot.py boot-test` | Boot and fault-injection tests, with logs in `build/boot-tests/` |
| `python tools/ynot.py boot-test --only TEXT` | Only the boot tests whose name contains `TEXT` |
| `python tools/ynot.py repro` | Builds twice in different directories and compares the results |
| `python tools/ynot.py snapshot FOLDER` | Types a session at the console and captures a real screenshot, the serial log and metadata. `--scene crash` or `--scene isolation` shows a crash report or hostile programs instead |
| `python tools/brand.py` | Draws every logo file again |
| `python tools/assets.py archive` | Makes the JPEG copies of the screenshots. Windows only |
| `python tools/ynot.py ci` | `check`, `repro` and `boot-test` |

Use the tool rather than plain `cargo build`. The loader, the kernel and programs are separate builds, and a `RUSTFLAGS` variable in your environment would replace the kernel's linker settings.

## Kernel command line

Set by `\YNOT\CMDLINE.TXT` in the image. A normal build leaves it empty.

| Option | Effect |
|---|---|
| `exit=qemu` | Reports the result through QEMU's debug-exit device. Never use it on real hardware |
| `fault=NAME` | Triggers a deliberate fault. Works only in `fault-injection` builds |
| `stress=threads` | Runs 400 short-lived threads. Works only in `fault-injection` builds |
| `stress=processes` | Runs `init` 20 more times. Works only in `fault-injection` builds |
| `stress=memory` | Overwrites every free frame. Works only in `fault-injection` builds |

## Adding a program

1. Add `user/programs/src/bin/NAME.rs`. Copy `echo.rs` for the shape.
2. Add `NAME` to `VOLUME_PROGRAMS` in `tools/ynot.py`, which puts it on the system volume as `programs/NAME`.
3. Type `run NAME` at the console. The program gets one channel: each line typed is a message to it, and each message it sends is shown as a line.

Only programs that must run before the volume can be read belong in `BOOT_PROGRAMS`.

Names use lower-case letters, digits and hyphens, up to 16 characters.

## Adding a system file

Put it under `system/`. Names can use printable ASCII except `/`, up to 40 characters. The volume is attached as a second disk, because there is no driver yet for the one that the system starts from.

## Troubleshooting

- **"The paging file is too small"** or **"Cannot set up guest memory"**: Windows has run out of committable memory. Close some programs.
