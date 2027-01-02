# Hardware compatibility

A platform is listed as working only after a recorded test on it.

## Platforms

| Platform | State | Evidence |
|---|---|---|
| QEMU 11.2.0, `q35`, UEFI (edk2), x86-64 | Boots | [M05 snapshot](SNAPSHOTS/M05_WINDOWS/README.md) |
| Any physical PC | **Never tested** | None |
| ARM64 | Not started (M7) | None |
| RISC-V | Not started | None |
| Any phone or tablet | Not started (M7) | None |

## Devices

| Device | State |
|---|---|
| COM1 serial port (16550) | Output only, in QEMU |
| Local APIC timer, x2APIC and memory-mapped | Working, in QEMU |
| UEFI linear framebuffer | Text and pictures, in QEMU at 1280 × 800 and 800 × 600 |
| PS/2 keyboard, US layout | Working, in QEMU |
| PS/2 mouse, three buttons, no wheel | Working, in QEMU |
| Touch, USB input | None |
| PCI devices | Found and listed, in QEMU (`q35` and `pc` machines) |
| I/O APIC | Working, in QEMU |
| Virtio disk | Read-only, in QEMU |
| SATA, NVMe and USB storage | None |
| Virtio network card | Working, in QEMU |
| Any other network card, Wi-Fi, Bluetooth, cellular | None |
| Graphics acceleration, audio, camera, sensors | None |
| Power management | None. ACPI tables are read, but not for power |

## Requirements

- A local APIC, and the legacy PC timer for calibration
- x86-64 processor with no-execute support, running four-level paging
- UEFI firmware, with Secure Boot off because the loader is not signed
- A 32-bit RGB or BGR framebuffer, or a serial port, to see any output
