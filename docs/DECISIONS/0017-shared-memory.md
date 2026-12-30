# 0017: Shared memory

**Status:** Accepted, 2026-12-30

## Context

M5 needs programs that draw and a program that puts their windows on the screen. One full screen of 1920 × 1080 pixels is 8 MiB, and a message holds 1 KiB. Copying a picture through messages would take about 8000 of them.

Shared memory weakens the isolation between programs on purpose, so it must be given explicitly and be hard to misuse.

## Decision

- **Shared memory is an object with a handle**, like a channel. A program creates it, maps it, and gives the handle to another in a message. Nobody can reach it without a handle.
- **A handle allows writing, or only reading.** Any holder can make another handle that only allows reading. None can be turned back.
- **The kernel chooses the address, and says how large the memory is and whether it is writable.** A program that receives memory never has to believe the sender.
- **It cannot shrink or disappear while someone uses it.** It is released when the last handle and the last mapping are gone. Otherwise one program could crash another by taking memory away.
- **It is never executable, and always starts as zeros.**
- **Limits:** 16 MiB for each object, 32 mappings for each program, and half of the machine's memory, or 1 GiB if that is less, for all of them together. What the kernel may still need stays out of reach, as for loading programs, and so do 16 MiB for starting others.
- The runtime library reads and writes it word by word with atomic operations, because the other side can change it at any moment. It does not offer an ordinary Rust reference to it.

## Alternatives

- **Larger messages.** Simple, but every picture would be copied twice, and programs could make the kernel hold many megabytes.
- **Drawing commands instead of pixels.** The kernel or a service would then need to know how to draw everything. That can be added on top later.
- **Lending memory with the right to take it back.** The borrower would have to survive losing it at any instruction.

## Consequences

- **Whoever reads shared memory must copy what it checks**, because the contents can change between two reads. The kernel already copies everything before it looks at it.
- Two programs that share writable memory can disturb each other's contents, but nothing else.
- One program can use up the shared memory of all. There is no quota for each program yet.
- Large network packets and faster file reads can use the same mechanism later.
