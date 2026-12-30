# 0014: Text screen and console

**Status:** Accepted, 2026-12-30

## Context

The keyboard, the file service, program loading and stopping all work, but only test programs use them together. A console brings them together, and is the first part of the system that a person can use. The kernel already draws its log on the screen, and there is only one screen.

## Decision

### Screen

- **The text screen is a device like the others**: a channel that `init` gets, served by the kernel's existing text renderer. It takes printable ASCII, a new line, "erase the last character" and "clear".
- **The kernel log leaves the screen while a program uses it**, and goes to the serial port only. It comes back when the program ends.
- **A kernel crash report takes the screen back**, unless the crash happened while drawing. Then it is on the serial port only, as before.
- What is on the screen is not copied to the serial port, because it can be private. Tests read the pixels of the emulated display instead.

### Console

- **An ordinary program, loaded from the system volume.** `init` gives it the launcher, the keyboard, the screen and the root directory.
- **A program that it runs gets one channel and nothing else.** Each typed line is a message to the program, and each message back is a line of output. The console removes control characters from that output, so a program cannot draw over what others wrote.
- **Ctrl+C stops the program that is running**, whether it cooperates or not ([ADR 0013](0013-stopping-programs.md)).
- `poll` also accepts processes, so that the console can wait for a key, for output and for the end of a program at once.

## Alternatives

- **Give programs the screen and the keyboard directly.** Simpler, but a program could then keep both, hide what it does, or read what is typed for another.
- **Draw text outside the kernel.** Right in the long run, and part of M5. It needs programs to share memory with the display first.

## Consequences

- Programs cannot get files or start others from the console yet, because it gives them nothing but the channel.
- One program runs at a time.
- The console holds the launcher, so whoever types at the keyboard can run every program on the volume. There are no users yet.
