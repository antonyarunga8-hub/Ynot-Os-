# 0010: Handles in messages

**Status:** Accepted, 2026-12-30

## Context

A service needs a separate channel for each client, and until now a program could only be given a handle when it started. A process has one thread, so a service also needs a way to wait for all of its clients at once.

Sending channels through channels has two known traps. Two ends can end up inside each other, where nobody can reach or free them. And a message can hold a channel that holds messages, without limit, which would let a program use up kernel memory.

## Decision

- **A message can carry one handle.** It moves: the sender loses it once the message is sent, and keeps it if sending fails.
- **A channel end that is on its way holds no handles itself.** An end with an unread handle cannot be sent (`Busy`), and a message with a handle waits while the end it goes to is on its way. So channels never nest more than one deep, which rules out both traps.
- **One handle at most waits in each direction** of a channel. A second one waits like a message to a full channel.
- An end cannot be sent through its own channel.
- **`poll` waits for several channels** and reports every one that is ready, so that a service can treat them fairly. A handle that is not a channel counts as ready, because receiving from it fails at once.
- **`try_send` never waits**, so that a client that does not read its answers cannot hold up a service.

## Alternatives

- **Find and free unreachable channels**, as Unix systems do for sockets. Allows any nesting, but it is a garbage collector in the kernel, and those have had serious bugs.
- **A thread for each client.** Programs would need threads, and a client could use up the service's.
- **Several handles in each message.** Nothing needs it yet.

## Consequences

- The kernel memory that a program can tie up stays bounded: at most 8 KiB of messages for each handle.
- A program that forwards a channel must first take any handle waiting in it.
