# M04, part seven: networking

![The network at the console](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The tool typed the commands on the emulated keyboard. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The address that the system was given, and three replies from the gateway, which is QEMU itself. Then a program that was stopped with Ctrl+C |
| Does not show | Datagrams and hostile traffic. That test, against a second machine written in Python, is in [peer-test.log](peer-test.log) |
| Device | QEMU emulator with a virtio disk and a virtio network card, not physical hardware or a real network |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 67 of 67 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
