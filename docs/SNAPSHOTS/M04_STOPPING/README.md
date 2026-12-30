# M04, part five: stopping programs

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The same as [part four](../M04_PROGRAMS/README.md), with the kernel that can stop programs |
| Does not show | Programs being stopped, which needs a test program. Its output is in [stopping-test.log](stopping-test.log) |
| Device | QEMU emulator with a virtio disk, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 53 of 53 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
