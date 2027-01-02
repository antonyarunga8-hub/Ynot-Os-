# API specification

**State: implemented, and unstable.** Programs and the kernel are built together from one commit. There is no promise that a program built for one version runs on another.

The source of truth is the [`abi`](../abi/src) crate. This page is an overview of it. Rust programs use the wrappers in [`user/runtime`](../user/runtime/src).

## Calling the kernel

Put the call number in `RAX` and up to four arguments in `RDI`, `RSI`, `RDX` and `R10`, then execute `int 0x80`. `RAX` returns zero or an error, and `RDX` a value. Every other register is preserved.

| Number | Call | Arguments | Returns |
|---|---|---|---|
| 0 | exit | code | Never |
| 1 | log | address, length | |
| 2 | channel | | Both ends of a new channel |
| 3 | send | channel, address, length, handle to give | |
| 4 | receive | channel, address, capacity | Length, and a handle if one came |
| 5 | close | handle | |
| 6 | start | launcher, name, length, handle to give | Process |
| 7 | wait | process | How it ended |
| 8 | poll | address of handles, count, milliseconds | A bit for each that is ready |
| 9 | try-send | As send | Fails instead of waiting |
| 10 | load | launcher, description of a program file, handle to give | Process |
| 11 | stop | process | |
| 12 | time | | Milliseconds since the start |
| 13 | memory | bytes | New shared memory |
| 14 | view | memory | A handle that only allows reading |
| 15 | map | memory | Address, size and whether it is writable |
| 16 | unmap | address | |

## Errors

| Code | Name | Meaning |
|---|---|---|
| 1 | UnknownCall | No such call |
| 2 | BadAddress | Not the program's own memory, or read-only |
| 3 | BadHandle | No such handle, or the wrong kind |
| 4 | TooLong | Over a limit, or larger than the buffer |
| 5 | Closed | The other end of the channel is gone |
| 6 | LimitReached | Too many handles, processes or mappings |
| 7 | OutOfMemory | |
| 8 | NotFound | |
| 9 | BadProgram | The program file or its name was refused |
| 10 | Busy | The channel end holds an unread handle |
| 11 | WouldWait | Only from calls that do not wait |

## Limits

| | |
|---|---|
| Message | 1024 bytes, and one handle |
| Line in the log | 200 bytes |
| Name of a program | 16 characters |
| Program file | 1 MiB |
| Handles in one poll | 64 |
| Stack | 64 KiB |

## Services

Services are programs that answer messages on a channel. Whoever holds the channel has the right to use them.

| Service | Messages | What it offers |
|---|---|---|
| Devices | `abi/src/devices.rs` | Keyboard, mouse, disk sectors, the text screen and network frames, from the kernel's drivers |
| Files | `abi/src/files.rs` | Open, read and list. Nothing can be written |
| Network | `abi/src/network.rs` | Status, ping and UDP ports |
| Display | `abi/src/display.rs` | One window for each channel, with the mouse and the keyboard, or the background |

## Planned

- **Planned (M6):** a stable, versioned interface, and permissions that a person grants.
- **Research required:** interfaces for languages other than Rust, and for programs with several threads.
