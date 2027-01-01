# System snapshots

Pictures of Ynot OS while it runs. Every one was taken from the screen of the emulated machine. None is a mockup, and none has been edited.

<!-- list: made by tools/assets.py -->
<!-- end of list -->

All of them show the x86-64 system in QEMU, **not physical hardware**. [manifest.json](manifest.json) has the exact build, emulator and checksums for each.

## How they are made

1. `python tools/ynot.py snapshot FOLDER` builds the system, boots it in QEMU, types and uses the mouse as a person would, and asks QEMU for the pixels of the screen. `--scene crash` and `--scene isolation` show a crash report and the test with hostile programs, which need test builds.
2. The PNG file, the kernel log and the details of the build go to a folder in [`docs/SNAPSHOTS`](../../docs/SNAPSHOTS/). **That is the evidence**, because PNG keeps every pixel.
3. `python tools/assets.py archive` makes a JPEG copy here, in the same size and with a quality of 95, for presentations.
4. `python tools/assets.py check`, which CI runs, compares everything with the list.

## Names

`AREA/ynot-os-WHAT-IT-SHOWS.jpg`, in lower case. An area gets a folder when there is something to show.

## What the pictures do and do not show

| | |
|---|---|
| Implemented | Everything in the pictures |
| Experimental | All of it, in the sense that nothing has been released |
| Not shown, because it does not exist | A desktop, settings, a file manager, phones, tablets, physical hardware and releases |

Older pictures show the system as it was then. The page of each original says what it shows, what it does not, and which tests passed.
