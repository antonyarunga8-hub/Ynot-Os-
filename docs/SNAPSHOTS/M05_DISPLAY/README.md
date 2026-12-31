# M05, part two: the display

![The Mandelbrot set, drawn by a program](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The tool typed the commands on the emulated keyboard, the last of them `draw mandelbrot`. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | A picture that an ordinary program calculated and drew in shared memory. The display service put it on the screen through the kernel's display driver |
| Does not show | Several pictures at once and hostile clients. That test is in [drawing-test.log](drawing-test.log). There are no windows and no mouse yet |
| Device | QEMU emulator, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 76 of 76 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence. The test report says "plus uncommitted changes" because this folder already existed, not yet committed, during that run. The hashes in both files are the same.

Three earlier complete runs of the same commit did not finish cleanly, because of the computer that ran them. It ran out of memory, which stopped the first run after 37 tests. In the second, the emulator itself crashed before the system printed anything, while Windows reported low memory. In the third, two tests ran out of time while the computer was asleep. Each of those tests passed when it was repeated.
