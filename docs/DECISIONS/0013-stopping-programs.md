# 0013: Stopping programs

**Status:** Accepted, 2026-12-30

## Context

A program that hangs keeps its memory, its place among the 32 processes and everything it holds. Nothing could end it from outside. The coming text console needs that.

A thread that is ended at an arbitrary moment can leave a lock held, a message half sent or memory without an owner. Systems that allowed it have regretted it.

## Decision

- **`stop` asks the kernel to end a process.** It takes effect only where the process holds nothing inside the kernel: before it returns to its own code, or while it waits. The call returns at once, and `wait` tells when the process has ended.
- **A program cannot refuse, delay or notice it.** A busy one is ended by the next timer tick, and a waiting one is woken. There is no handler to run first.
- **The process handle that a program gets when it starts another is the right to stop it**, as it already is the right to wait for it. Nobody else can.
- What it held is closed, as when it ends by itself, so its peers notice.
- **Programs that it started keep running.** Whoever wants to end them needs handles to them.

## Alternatives

- **A signal that the program can handle**, as in Unix. Useful for saving work, but a message on a channel can already ask politely. This call is for when that failed.
- **Ending a whole family of processes.** Convenient for a shell. It can be added once there is something that needs it.
- **A separate handle for the right to stop.** Stricter, but nothing yet wants to give away only one of the two.

## Consequences

- A stopped program loses unsaved work.
- Kernel code that waits on behalf of a program must be ready to give up. A new system call that waits has to use the same helper.
