# 0012: Loading programs from files

**Status:** Accepted, 2026-12-30

## Context

Until now every program had to be in the archive that the boot loader hands over. Programs should come from the system volume. But only the file service can read it, and that is an isolated program, so the kernel cannot simply open a file.

## Decision

- **A program reads the file, and passes its contents to the kernel** with a new call, `load`. The kernel never talks to the file service.
- **`load` needs the same launcher handle as `start`.** Being able to read a file gives nobody the right to run it.
- **The kernel copies the file before checking it**, so that nothing can change it in between. One is copied at a time, and it can be up to 1 MiB.
- **The boot archive keeps `init` and `files`**, which must run before the volume can be read. Everything else belongs on the volume.
- **Programs cannot take the memory that the kernel may still need**: starting one fails if too little would be left for the kernel heap to reach its limit.

## Alternatives

- **The kernel asks the file service.** Shorter for programs, but the kernel would then wait for, and trust the answers of, an ordinary program.
- **A loader program that builds the new address space itself.** The parser would leave the kernel, which is attractive. It needs calls for changing another process's memory, which nothing else needs yet.

## Consequences

- The kernel's program parser now sees files from a disk. It was written for hostile input, and is tested with damaged files on the host and in the running system.
- **Volumes are not signed**, so whoever can write to the disk chooses which programs run. They still get only the handles that `init` gives them. Signatures belong with verified boot, in M8.
- The name of a loaded program is chosen by whoever loads it, and appears in the log.
