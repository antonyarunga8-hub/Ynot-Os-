# 0006: The kernel owns its address space, and corruption is fatal

**Status:** Accepted, 2026-12-29

## Context

The loader's page tables lived in loader memory and mapped the kernel image twice: once with correct permissions, and once, writable, through the direct map. The kernel also needed dynamic memory, and a policy for what to do when that memory is damaged.

## Decision

- Copy the page tables into kernel memory at boot, remove the second mapping of the image, and reclaim the loader's memory.
- Put page-table logic in a crate with no unsafe code that runs on the host against simulated memory.
- Refuse any mapping that is both writable and executable.
- Treat heap corruption as fatal. Treat running out of memory as an error the caller may handle.

## Consequences

- Page-table bugs can be found by ordinary unit tests.
- Loading new kernel code at run time, for example driver modules, will need an explicit write-then-protect step.
- A heap bug in any part of the kernel stops the whole system. This is safer than continuing, and is one more reason to move services out of the kernel over time.
