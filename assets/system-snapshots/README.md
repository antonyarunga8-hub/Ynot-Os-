# System snapshots

Pictures of Ynot OS while it runs. Every one was taken from the screen of the emulated machine. None is a mockup, and none has been edited.

<!-- list: made by tools/assets.py -->
| Image | Shows | Captured | Commit | Original |
|---|---|---|---|---|
| [boot/ynot-os-first-boot-x86_64.jpg](boot/ynot-os-first-boot-x86_64.jpg) | The first boot: kernel entry and self-tests | 2026-12-29 | Before the first commit | [PNG and details](../../docs/SNAPSHOTS/M01_BOOT/) |
| [memory/ynot-os-memory-verification.jpg](memory/ynot-os-memory-verification.jpg) | Self-tests of the frame allocator, page tables and heap, and the timer | 2026-12-29 | `4cf7f14` | [PNG and details](../../docs/SNAPSHOTS/M02_KERNEL/) |
| [scheduler/ynot-os-scheduler-self-test.jpg](scheduler/ynot-os-scheduler-self-test.jpg) | Self-test of threads and the scheduler | 2026-12-29 | `32f4aff` | [PNG and details](../../docs/SNAPSHOTS/M03_THREADS/) |
| [processes/ynot-os-isolated-programs.jpg](processes/ynot-os-isolated-programs.jpg) | Two isolated programs exchange messages | 2026-12-29 | `0e4a164` | [PNG and details](../../docs/SNAPSHOTS/M03_PROCESSES/) |
| [processes/ynot-os-loaded-program.jpg](processes/ynot-os-loaded-program.jpg) | A program loaded from the system volume | 2026-12-30 | `506ed9c` | [PNG and details](../../docs/SNAPSHOTS/M04_PROGRAMS/) |
| [drivers/ynot-os-device-discovery.jpg](drivers/ynot-os-device-discovery.jpg) | ACPI tables and PCI devices | 2026-12-29 | `8dcbb51` | [PNG and details](../../docs/SNAPSHOTS/M04_DEVICES/) |
| [drivers/ynot-os-keyboard-and-disk.jpg](drivers/ynot-os-keyboard-and-disk.jpg) | The keyboard and disk drivers start | 2026-12-29 | `ca874a4` | [PNG and details](../../docs/SNAPSHOTS/M04_DRIVERS/) |
| [filesystem/ynot-os-file-service.jpg](filesystem/ynot-os-file-service.jpg) | Files read from the system volume | 2026-12-30 | `2260d94` | [PNG and details](../../docs/SNAPSHOTS/M04_FILES/) |
| [console/ynot-os-console-session.jpg](console/ynot-os-console-session.jpg) | A session at the text console | 2026-12-30 | `dee22e0` | [PNG and details](../../docs/SNAPSHOTS/M04_CONSOLE/) |
| [networking/ynot-os-network-and-ping.jpg](networking/ynot-os-network-and-ping.jpg) | An address from DHCP, and ping | 2026-12-30 | `1da36ce` | [PNG and details](../../docs/SNAPSHOTS/M04_NETWORK/) |
| [graphics/ynot-os-first-picture.jpg](graphics/ynot-os-first-picture.jpg) | A program draws the Mandelbrot set | 2026-12-31 | `a8f61e4` | [PNG and details](../../docs/SNAPSHOTS/M05_DISPLAY/) |
| [graphics/ynot-os-mouse-and-paint.jpg](graphics/ynot-os-mouse-and-paint.jpg) | Painting with the mouse | 2026-12-31 | `306be93` | [PNG and details](../../docs/SNAPSHOTS/M05_MOUSE/) |
| [graphics/ynot-os-windows.jpg](graphics/ynot-os-windows.jpg) | Three programs in windows | 2027-01-01 | `df0befb` | [PNG and details](../../docs/SNAPSHOTS/M05_WINDOWS/) |
| [graphics/ynot-os-desktop.jpg](graphics/ynot-os-desktop.jpg) | The desktop, and programs that were started with the mouse | 2027-01-02 | `52db4dd` | [PNG and details](../../docs/SNAPSHOTS/M05_DESKTOP/) |
| [kernel/ynot-os-crash-report.jpg](kernel/ynot-os-crash-report.jpg) | The crash report after a deliberate read of address zero in the kernel | 2027-01-01 | `c0c47bb` | [PNG and details](../../docs/SNAPSHOTS/M05_CRASH_REPORT/) |
| [security/ynot-os-isolation-test.jpg](security/ynot-os-isolation-test.jpg) | The end of the test in which hostile programs attack the kernel | 2027-01-01 | `cd7e57e` | [PNG and details](../../docs/SNAPSHOTS/M05_ISOLATION_TEST/) |
<!-- end of list -->

All of them show the x86-64 system in QEMU, **not physical hardware**. [manifest.json](manifest.json) has the exact build, emulator and checksums for each.

## How they are made

1. `python tools/ynot.py snapshot FOLDER` builds the system, boots it in QEMU, types and uses the mouse as a person would, and asks QEMU for the pixels of the screen. `--scene crash` and `--scene isolation` show a crash report and the test with hostile programs, which need test builds.
2. The PNG file, the kernel log and the details of the build go to a folder in [`docs/SNAPSHOTS`](../../docs/SNAPSHOTS/). **That is the evidence**, because PNG keeps every pixel.
3. `python tools/assets.py archive` makes a JPEG copy here, in the same size and with a quality of 95, for presentations.
4. `python tools/assets.py check`, which CI runs, compares everything with the list.

## Names

`AREA/ynot-os-WHAT-IT-SHOWS.jpg`, in lower case. An area gets a folder when there is something to show.

## What the pictures do and do not show

| | |
|---|---|
| Implemented | Everything in the pictures |
| Experimental | All of it, in the sense that nothing has been released |
| Not shown, because it does not exist | A desktop, settings, a file manager, phones, tablets, physical hardware and releases |

Older pictures show the system as it was then. The page of each original says what it shows, what it does not, and which tests passed.
