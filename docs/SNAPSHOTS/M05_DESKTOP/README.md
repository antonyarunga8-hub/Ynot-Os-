# M05, part five: the desktop

![The desktop with two programs that were started with the mouse](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot FOLDER --scene desktop`. The tool clicked both tiles with the emulated mouse, moved the windows, and painted. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The background, which is the symbol of Ynot OS, larger than the screen. Two tiles, one for each program on the list. The console, which says what was started. `mandelbrot` and `paint`, in windows |
| Does not show | Tiles below the pointer, and what happens without a desktop or with a faulty one. The first is in [desktop-test.log](desktop-test.log), which is the log of a test |
| Device | QEMU's keyboard, mouse and screen, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | 87 of 87 boot tests passed on this build: [boot-tests.json](boot-tests.json) |

The commit in the metadata is the one that was built. Later commits changed only documents, evidence and tests. Two tests, of windows and of the console, were extended after the full run. They, and the others that use the same test program, were run again on their own and passed. CI runs all of them for the pull request.
