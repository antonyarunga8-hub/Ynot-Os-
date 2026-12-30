# M04, part six: the console

![A session at the console](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The tool typed the commands on the emulated keyboard. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | Commands typed at the console, files read from the system volume, and two programs that were stopped with Ctrl+C. `primes` never ends by itself |
| Does not show | Hostile programs at the console. That session, with the text of each screen as read from its pixels, is in [console-test.log](console-test.log) |
| Device | QEMU emulator with a virtio disk, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 59 of 59 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
