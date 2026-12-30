# 0018: Display

**Status:** Accepted, 2026-12-30

## Context

Programs can share memory ([ADR 0017](0017-shared-memory.md)), but only the kernel can draw, and only text. M5 needs several programs on one screen. A crash report must still be able to take the screen, whatever a program does with it.

## Decision

- **The kernel keeps the screen's memory to itself.** Its display driver takes one picture of the whole screen in shared memory, and copies the parts that it is told to show. So a program never touches device memory or needs to know the format of its pixels, and the kernel can take the screen back at any time.
- **An isolated program, `display`, decides what the screen shows.** It puts the pictures of other programs together into that one picture. It is loaded from the system volume, and `init` gives it the display device.
- **A channel to it is the right to show one picture**, in shared memory that the program draws in. Reading is all that `display` needs, so a program gives it a read-only handle.
- **The console gives that right only on request.** `draw PROGRAM` runs a program with it, and `run PROGRAM` without it, as before.
- **Pictures are in the middle of the screen, the newest on top.** Positions, moving and focus come with windows.
- **Text and pictures take turns.** While there is a picture, the text screen keeps its contents but does not draw. When the last picture goes, or the kernel crashes, the text appears again.
- A pixel is 32 bits: `0x00RRGGBB`.
- Every request gets one answer. A program that waits for it draws no faster than the screen can follow.

## Alternatives

- **Map the screen's memory into the display program.** One copy less. But that memory is slow to read, its format differs between machines, and taking it back would mean pulling it away from a running program.
- **Put pictures together in the kernel.** Fewer switches, but it puts the most complicated part of drawing in the most trusted place.
- **Give every program the whole screen in turn.** Enough for games, but not for a desktop.

## Consequences

- Each pixel is copied twice: into the whole picture, and onto the screen. That is measurable later, and nothing depends on it.
- A program can see only its own picture. `display` can see them all, so it must be trusted with what is on the screen.
- A picture can look like something else, such as the console asking for a password. Until windows have borders that a program cannot draw, only Ctrl+C tells the difference.
- The whole screen must fit into one piece of shared memory, 16 MiB. That is enough for 2560 × 1600, and not for 3840 × 2160.
- Nothing waits for the screen's refresh, so moving pictures can tear.
