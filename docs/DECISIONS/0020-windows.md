# 0020: Windows

**Status:** Accepted, 2026-12-31

## Context

The display service shows several pictures ([ADR 0018](0018-display.md)) and a pointer ([ADR 0019](0019-mouse.md)). But pictures cannot be moved, a program can imitate any other, keys go only to the console, and the console disappears behind the first picture.

## Decision

### Frames

- **The display service puts every picture in a window**, with a border and a title that it draws itself. A program cannot draw there, or put a picture on the screen without them.
- **The title comes from whoever gave the right to the window**, not from the program that uses it. The console gives the name that was typed.
- **A window is always entirely on the screen.** So its frame cannot be hidden by moving it, only by other windows, which have frames too.
- A drag on the title moves the window. The cross closes it at once, by closing the program's channel, whether or not the program agrees. The console's window has no cross, because closing it would end the session.

### Keys and focus

- **The window in front has the keyboard.** There is no other notion of focus, so what is typed goes to what can be seen.
- **The display service gets the keyboard**, and passes keys to that window only, on the channel that also carries the pointer. A click anywhere in a window brings it to the front, and Alt+Tab goes through the windows without a mouse.
- **Only a program's first picture comes to the front by itself.** If it hides its picture and shows another, that goes to the back. So it cannot take the keyboard again whenever it likes.

### Console

- **The console is a window like the others.** It draws its own text with the code that the kernel uses for its log, which moves to a crate of its own.
- **`draw` starts a program and returns to the prompt**, so several can run. `programs` lists them and `stop` ends one. `run` still waits for the program, and passes lines to it.
- **Without a display service, the console uses the text screen and the keyboard as before.** `init` gives the keyboard away only after the service has said that it works.

## Alternatives

- **Let programs draw their own frames.** Less work for the service, but then nothing on the screen can be trusted.
- **Ask a program to close its window.** Lets it save something first, but a program could refuse. Asking first can be added once there is something to save.
- **Focus separate from the order of windows.** Some people like to type into a window at the back, but then it is easier to type a password into the wrong place.
- **Keep the console on the text screen**, and switch between it and the pictures with a key. Less work now, and nothing that a desktop could keep.

## Consequences

- If the display service fails while it runs, the console ends with it, because the keyboard has gone. Before, the console kept working. The kernel log then returns to the screen.
- Without a keyboard, the console's window stays open and waits, because there may be a mouse. Before, the console ended.
- Keys that are pressed while no window is open are lost.
- A program that starts late can still take the keyboard once, with its first picture.
- A picture must leave room for the frame. The service tells programs the largest size that fits.
- Windows have a fixed size.
