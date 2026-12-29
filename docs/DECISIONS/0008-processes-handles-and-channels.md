# 0008: Processes, handles and channels

**Status:** Accepted, 2026-12-29

## Context

M3 requires isolated tasks that communicate. The choices made here shape every later service and application, and are hard to change once programs depend on them.

## Decision

- **Handles are the only authority.** A program can act only on objects it was given or created. There are no global names or privileged users to fall back on.
- **Channels carry copied messages.** They are bounded, ordered and two-way, and the kernel does the copying.
- **The kernel never uses a program's pointers.** It walks the program's page tables and copies through the direct map.
- **System calls use `int 0x80`** and share the exception entry path.
- **Programs cannot use vector or floating-point instructions** until the kernel saves that state.
- **Programs come from an archive in the boot image** until there is a filesystem. The loader passes it on, which makes this boot protocol version 2.

## Alternatives

- **`syscall` and `sysret`.** Faster, but they start on the program's stack and need per-processor setup, and `sysret` has a history of serious bugs. The interrupt path was already tested. Revisit when something measurable is slow. Programs reach the kernel only through `user/runtime`, so few files would change.
- **Reading program memory directly, with SMAP lifted for the copy.** Faster for large copies, but older processors have no SMAP, and one missing check would expose the kernel.
- **Shared memory instead of messages.** Needed later for graphics and storage, but much harder to use safely.

## Consequences

- Copying limits throughput. That is fine for control messages, not for bulk data.
- Languages and libraries that need floating point cannot run yet.
- Permissions for applications (M6) can be built from handles rather than added on top.
