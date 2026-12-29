# M03, part two: isolated programs

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [part one](../M03_THREADS/README.md), then two programs, `init` and `echo`, exchanging messages from separate address spaces |
| Does not show | The hostile programs. They run only in the test image; see the results below |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 39 of 39 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
