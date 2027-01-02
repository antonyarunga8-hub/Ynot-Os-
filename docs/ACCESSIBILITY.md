# Accessibility

**State: almost nothing is implemented.** The [vision](VISION.md) calls accessibility a core capability. Today the system cannot be used without seeing the screen.

| Need | State | Today |
|---|---|---|
| Use without a mouse | In progress | The console and switching windows (Alt+Tab) need only the keyboard. Moving and closing windows and the tiles of the desktop need the mouse, but `stop` and `draw` do the same |
| Use without a keyboard | Planned | Nothing can be typed or started without one |
| Readable contrast | Implemented for frames and the console | White text on the titles has a contrast of at least 5 |
| Larger text | Planned | Text is twice as large on screens that are at least 1000 pixels wide. Nobody can choose it |
| Information that does not depend on color | In progress | The window in front differs from others by its color, and by being in front |
| Screen reader | Planned | Blocked: there is no audio, and windows are only pixels to the system |
| Keyboard layouts and languages | Planned | US layout and ASCII only |
| Less movement | Not needed yet | Nothing moves by itself |

## What the design must keep possible

A window is a picture, so the system does not know what is in it. Before common controls are designed in M6, they need a description that a screen reader can use. Adding that later would mean changing every application.
