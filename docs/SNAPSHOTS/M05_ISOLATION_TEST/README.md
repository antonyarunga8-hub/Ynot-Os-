# The isolation test

![The kernel stops hostile programs](screen.png)

A real capture, taken by `python tools/ynot.py snapshot FOLDER --scene isolation`. The whole log is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The end of a test in which one program after another attacks the release kernel. The lines marked "error" are attacks that the processor caught, each followed by the end of the program. "forged" is an attempt to imitate the kernel in the log, which stays marked as coming from a program |
| Result | All 28 attacks failed, as they should |
| Important | The attacks that we thought of. It does not prove that there are no others. See the [security architecture](../../SECURITY_ARCHITECTURE.md) |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
