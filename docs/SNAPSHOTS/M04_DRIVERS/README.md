# M04, part two: keyboard and disk

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [part one](../M04_DEVICES/README.md), plus the keyboard and disk drivers starting, and `init` asking the disk for its size |
| Does not show | Typing and disk reads, which need a test program. Its output is in [typing-test.log](typing-test.log) |
| Device | QEMU emulator with a virtio disk, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 43 of 43 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
