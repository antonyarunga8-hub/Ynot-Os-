# M04, part three: files

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [part two](../M04_DRIVERS/README.md), plus `init` listing the system volume and printing a file from it, through the file service |
| Does not show | The tests with hostile clients and a damaged sector, which need a test program. Its output is in [storage-test.log](storage-test.log) |
| Device | QEMU emulator with a virtio disk, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 48 of 48 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
