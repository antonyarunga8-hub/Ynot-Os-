# M04, part four: programs from the volume

![Kernel boot log](screen.png)

A real capture of the release kernel's framebuffer, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The matching serial output is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Everything in [part three](../M04_FILES/README.md), but only `init` and `files` are in the boot image. `echo` is loaded from the system volume and answers |
| Does not show | The tests with damaged, hostile and greedy program files, which need a test program. Its output is in [storage-test.log](storage-test.log) |
| Device | QEMU emulator with a virtio disk, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 50 of 50 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
