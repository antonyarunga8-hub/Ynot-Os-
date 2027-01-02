# M05, part four: windows

![Three programs in windows](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The tool typed the commands on the emulated keyboard, and moved the windows and painted with the emulated mouse. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The console, `mandelbrot` and `paint`, which run at the same time. The display service drew the frames, the titles and the pointer. `paint` is in front, so its frame is blue |
| Does not show | Closing a window, switching with Alt+Tab, and programs that break the rules. That test is in [windows-test.log](windows-test.log) |
| Device | QEMU's keyboard, mouse and screen, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): **only the 19 tests that concern windows, the mouse, the display and the console were run on this build.** Each passed. The full set has not finished on it, because the computer was busy with other work. CI runs all of it for the pull request |

The report includes three runs that failed before the same test passed. One test typed before the console had a window, and one ended the machine before a crash report was complete; both tests were corrected. In the third, the emulator itself crashed. In one more run, whose report was overwritten, the emulator did not start.

An attempt at the full set was stopped after 15 tests, because the computer had run out of memory: 13 had passed, one had reached its time limit, and in one the emulator had crashed. Those two have not been repeated.

After the merge, on 2 January 2027, CI ran the full set for the first time: [80 of 81 tests passed](https://github.com/antonyarunga8-hub/Ynot-Os-/actions/runs/53248300099). "painting with the mouse" failed because of the test itself. It left the pointer on the line of the console that it then read. The test was corrected, and passes.

The commit in the metadata is the one that was built. Later commits changed only tests and evidence.
