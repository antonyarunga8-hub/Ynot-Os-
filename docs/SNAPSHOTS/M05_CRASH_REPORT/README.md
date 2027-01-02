# A kernel crash report

![The report after a read of address zero](screen.png)

A real capture, taken by `python tools/ynot.py snapshot FOLDER --scene crash`. The kernel log is in [serial.log](serial.log).

| | |
|---|---|
| Shows | What the kernel reports after an exception in its own code: the kind, the thread, the address and the registers. It then stops |
| Important | **The fault was caused on purpose**, after the console had ended. Only a kernel that is built for tests can be asked for it, and the released one ignores the request |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test | `fault: null-read` in `tools/ynot.py boot-test` checks the same report. It was not run for this capture |
