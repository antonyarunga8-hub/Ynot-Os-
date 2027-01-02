# 0021: Desktop

**Status:** Accepted, 2027-01-02

## Context

Programs run in windows ([ADR 0020](0020-windows.md)), but only someone who knows the commands can start them. M5 asks for an interactive desktop: a background, and starting programs with the mouse.

## Decision

- **The desktop is a program of its own**, isolated like any other. It draws the background, and a tile for each program on a list. A click starts the program.
- **It cannot start anything itself.** It sends the console the name of a program, and the console then does the same as for a typed `draw`. So everything that runs is in one list, whoever started it, and `stop` works for all of it.
- **The console does not trust it.** If a message is not a name that a program can have, the console does not listen to it again.
- **The background is a right of its own.** Only whoever holds the first channel to the display service can ask for it, and only once at a time. Its picture has exactly the size of the screen and no frame. It is behind every window, never comes to the front, and never hears of keys.
- **The list is a file**, `desktop.txt` on the system volume, with one name on each line. The desktop gets the right to read that file, and not the volume.
- **The console stays open**, and the session still ends with it.
- **A click is a press and a release on the same tile**, as for the cross of a window.
- **The background is the wallpaper of the [brand](../../assets/branding/BRAND_GUIDELINES.md)**, calculated from its coordinates. So it is sharp at every size, and no image format is needed.

## Alternatives

- **Draw the desktop in the display service.** Fewer messages, but the service that everything depends on would become larger, and would need the right to start programs.
- **Draw it in the console.** The console already starts programs, but a fault in the drawing would then end the session.
- **Give the desktop the right to start programs.** The kernel's right to start programs is all or nothing, and cannot be copied. It would need both, and two programs would then keep lists of what runs.
- **Show every program on the volume.** Most of them do nothing useful in a window, such as the services.
- **A bar that windows cannot cover.** Useful once it can show the open windows. It takes space from every window, so it is left for when there is more to put in it.

## Consequences

- If the desktop ends or cannot be loaded, the console and every window keep working, with one color behind them. It is not started again.
- If it does not end with the session, `init` stops it after ten seconds.
- Windows can cover the tiles. They must then be moved, or the program started with `draw`.
- The tiles need the mouse. With the keyboard, `draw` does the same.
- While the console is busy with a command such as `ping`, a click waits until it is done.
- Every program looks the same except for its name and first letter. Icons need a file format for applications, which is part of M6.
- The background takes another 4 MiB on a screen of 1280 × 800.
