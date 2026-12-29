# 0003: Our own UEFI boot loader and boot protocol

**Status:** Accepted, 2026-12-29

## Context

Existing loaders such as Limine or GRUB would work, but would put someone else's design at the root of our trust chain.

## Decision

Write a small UEFI loader. It does only what must happen before the kernel runs, and passes a versioned structure to the kernel. Legacy BIOS is not supported.

## Consequences

- Verified boot can be designed end to end.
- The loader sets up final page permissions, so the kernel is never writable and executable at once, even in its first instruction.
- Each architecture needs its own hand-off code. UEFI also covers many ARM64 machines, but not most phones.
