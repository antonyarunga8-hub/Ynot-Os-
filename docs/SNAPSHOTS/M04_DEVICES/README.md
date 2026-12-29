# M04, part one: device discovery

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [M03](../M03_PROCESSES/README.md), plus the ACPI tables and PCI devices that the kernel found |
| Does not show | Any of those devices in use. None has a driver yet |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 41 of 41 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
