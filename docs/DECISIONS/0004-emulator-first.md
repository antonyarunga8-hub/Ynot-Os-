# 0004: x86-64 first, in an emulator

**Status:** Accepted, 2026-12-29

## Context

The blueprint targets x86-64, then ARM64, then RISC-V, with desktops and laptops as the first real hardware.

## Decision

Develop and test against QEMU with UEFI firmware. Do not run on physical hardware until there is a dedicated test machine and the cache-attribute limitation in the [kernel design](../KERNEL_DESIGN.md) is resolved.

## Consequences

- Every test is automated and repeatable, and no one's computer is at risk.
- Emulation hides real problems with timing, caches and firmware. Passing in QEMU says nothing about compatibility with real devices.
