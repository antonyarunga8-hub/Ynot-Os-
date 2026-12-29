# M01: first boot

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Kernel entry, CPU identification, exception self-test, protections, memory map, frame allocator self-test |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json) |

The metadata records no commit because the repository had none when this was captured. The SHA-256 hashes identify the exact binaries instead, and the build is reproducible.
