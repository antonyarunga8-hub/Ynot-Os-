# M03, part one: threads and scheduler

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [M02](../M02_KERNEL/README.md), plus the scheduler self-test: preemption, register preservation, locking, sleeping and cleanup |
| Does not show | User mode, isolated processes or IPC, which M3 still needs |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 31 of 31 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
