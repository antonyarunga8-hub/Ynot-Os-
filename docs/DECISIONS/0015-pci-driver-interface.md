# 0015: A common interface for PCI drivers

**Status:** Accepted, 2026-12-30

## Context

The disk driver was found, started and connected to its interrupt by code written for it alone. The network card is the second PCI device, so there are now two examples to design from.

## Decision

- **A driver is an entry in one table**: the kind of device, the identifiers it supports, a function that starts one, and a function for its interrupt.
- **The kernel does the rest.** It matches devices to drivers, gives each driver an interrupt vector, and logs what it found or what went wrong. The system runs without any of them.
- **Virtio devices share one layer** for negotiation, interrupts and queues. A driver adds only what its kind of device needs.
- Programs still see a device as a channel, as [ADR 0009](0009-where-drivers-run.md) decided.

## Alternatives

- **A trait with an object for each device.** It would allow several devices of a kind. Nothing needs that yet, and the table can grow into it.
- **Loadable drivers.** The kernel would have to trust code from a disk that is not authenticated.

## Consequences

- One device of each kind is used: the first.
- Devices that are not on PCI, such as the keyboard, stay outside this interface.
