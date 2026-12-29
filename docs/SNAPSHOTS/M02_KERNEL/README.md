# M02: memory management and timer

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [M01](../M01_BOOT/README.md), plus page-table relocation, the heap, loader memory reclaim and timer interrupts |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 27 of 27 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
