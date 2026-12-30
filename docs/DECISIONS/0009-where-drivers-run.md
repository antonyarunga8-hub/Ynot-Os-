# 0009: Where drivers and services run

**Status:** Proposed, 2026-12-29. Nothing has been built on it yet.

## Context

M4 adds the first drivers (keyboard, disk) and the first service (a filesystem). Each can run inside the kernel or as an isolated program. [ADR 0001](0001-modular-monolithic-kernel.md) starts with a monolithic kernel, but was written before isolated programs and channels existed.

A device that uses direct memory access (DMA) can read and write any physical memory. Only an IOMMU can limit that, and we do not support one yet. So a disk driver outside the kernel could still take over the machine through its device.

## Proposal

- **Drivers start inside the kernel**, small, and split into portable logic that is tested on the host and a thin layer that touches the device.
- **Services run as isolated programs.** The filesystem is the first, and reaches the disk through a handle.
- **Programs see a device only as a handle.** Whether a driver is in the kernel does not show, so it can move out later without changing the programs that use it.
- **Revisit once an IOMMU is supported**, starting with the drivers that parse the most untrusted input: USB and network.

## Alternatives

- **All drivers as isolated programs now.** A crashed driver would not stop the system. But it needs shared memory, interrupt delivery and DMA memory for programs first, and without an IOMMU it would not protect against a malicious driver.
- **Drivers and filesystem in the kernel.** Fastest to build. But a filesystem parses complex, untrusted data and never needs to touch hardware, which makes it the worst thing to trust with the kernel.

## Consequences

- A bug in a driver can still crash the kernel. Rust and host tests reduce that risk but do not remove it.
- Messages carry at most 1 KiB, so reading files will be slow until programs can share memory.
