# Application platform

**State: planned (M6).** There is no SDK, no package format and no stable interface. This page separates what exists from what is intended.

| Part | State | Today |
|---|---|---|
| Programs in their own address space | Implemented | ELF files for x86-64, loaded from the read-only system volume |
| Runtime library | Implemented, unstable | [`user/runtime`](../user/runtime/src), for Rust, built with the system |
| Rights | Implemented as handles | A program gets one channel, and a window if the console gives it one. It gets nothing else |
| Windows, mouse and keyboard | Implemented | One window for each program, without common controls such as buttons |
| Installing a program | Planned | Programs are put on the volume when it is built. Blocked by writable storage |
| Packages and signatures | Planned | Signatures need the work on keys in M8 |
| Permissions that a person can see and take back | Planned | |
| Files and network for applications | Planned | The services exist, but the console does not pass them on |
| Controls, layout and text input | Planned | |
| Languages other than Rust | Research required | |
| Running programs made for other systems | Research required | Not promised |

How to write a program today is in the [build guide](BUILD_GUIDE.md#adding-a-program), and the calls are in the [API specification](API_SPECIFICATION.md).

## Rules for the design

- A program has no right that it was not given. This is how handles work now, and packages must not weaken it.
- A program must not be able to choose a name or a title that misleads. The display service already draws the title, from the name of the program's file.
- The interface becomes stable only after independently written programs have used it.
