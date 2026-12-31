# 0019: Mouse and pointer

**Status:** Accepted, 2026-12-31

## Context

A desktop needs something to point with. Programs can show pictures ([ADR 0018](0018-display.md)), but get only typed lines. The PC's keyboard controller also connects a mouse, and the kernel has thrown its bytes away until now.

## Decision

### Driver

- **The PS/2 mouse, in the kernel**, like the other drivers ([ADR 0009](0009-where-drivers-run.md)). It shares the controller and one interrupt handler with the keyboard, and either works without the other.
- **It reports movement and buttons, not a position**, because only the display service knows the screen.
- **Movement is added up when nobody reads it**, so a slow reader gets fewer messages but ends up in the right place. Clicks are kept in order, up to 16 changes. After that only the final state is certain.

### Pointer

- **The display service gets the mouse, and draws the pointer.** It is in front of every picture. It appears with the first movement, and only while there is a picture, because the text screen has no use for it.
- **A program learns only what happens over its own picture**: the position in that picture and the buttons. When the pointer leaves, or something covers the picture, it is told that too, and nothing after that.
- **A pressed button keeps the pointer.** Until it is released, everything goes to the picture where it was pressed, also from outside. So a drag does not end at an edge, and does not begin anything in another program.
- **A program asks for each event**, on a channel of its own, and gets an answer when there is one. So the service never waits and never fills a channel, and stores at most 16 events for each program. While it is not asked, it adds up movement in the same way as the driver.

## Alternatives

- **USB mice.** Most real machines have them, but they need a USB driver, which is much larger. Firmware often presents them as PS/2, as it does with keyboards.
- **A tablet device with absolute positions**, as emulators offer. More comfortable in a window, but it exists only there.
- **Send events without being asked.** Fewer messages, but a program that is slow would miss some, perhaps the release of a button.
- **Give programs the mouse.** One could then follow what happens in the others.

## Consequences

- Every event takes two messages. That is far below what the system can handle.
- No wheel, no acceleration, and no other pointer shapes yet.
- A mouse that is connected while the system runs is not noticed.
- Keys still go only to the console. Sending them to the right program comes with windows.
