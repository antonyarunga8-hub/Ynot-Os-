# M05, part three: the mouse

![Painting with the mouse](screen.png)

A real capture of the release system's screen, taken through QEMU's monitor by `python tools/ynot.py snapshot`. The tool typed `draw paint` on the emulated keyboard, then picked the colors and drew the letters by moving and pressing the emulated mouse. The kernel log of the same boot is in [serial.log](serial.log).

| | |
|---|---|
| Shows | The pointer, drawn by the display service, and a program that paints with what the service tells it about the mouse |
| Does not show | Several pictures, dragging between them, and hostile clients. That test is in [pointing-test.log](pointing-test.log). There are no windows yet |
| Device | QEMU's PS/2 mouse, not physical hardware |
| Build and environment | [metadata.json](metadata.json) |
| Test status | [boot-tests.json](boot-tests.json): 79 of 79 passed |

The commit named in the metadata is the one that was built and tested. The commit that adds this folder contains only evidence.
