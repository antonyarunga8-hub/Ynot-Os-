# 0011: Read-only volumes and the file service

**Status:** Accepted, 2026-12-30

## Context

M4 needs a filesystem, as an isolated program ([ADR 0009](0009-where-drivers-run.md)). Its first job is to hold the system's own files, which do not change while the system runs. The disk driver is read-only too.

## Decision

### Format

- **Our own read-only format**, written by `tools/image.py` and read by `user/fs`. Each file and directory is one run of sectors, and directories are sorted by name.
- **Every sector ends with a CRC-32** of its contents and its position, so a damaged or misplaced sector is an error and never wrong data.

### Access

- **A channel to the service stands for one file or directory.** Opening a path gives a new channel, and paths start from the directory they are sent to.
- **There is no way up.** `..` does not exist, so a program that is given one directory can reach only what is inside it.
- `init` gives the service the disk, and gets the root directory.
- The service drops a client that does not read its answers.

## Alternatives

- **FAT**, which other systems can read and write. It has no checksums, and its chains and long names are a rich source of parser bugs. We will need it for exchanging files, but not for system files.
- **ext4 or similar.** Far more than a read-only system volume needs.
- **Paths from a global root, with permission checks.** Familiar, but every program could then name every file, and each check would be a chance for a mistake.

## Consequences

- Other systems cannot open these volumes.
- **The checksums detect accidents, not attackers.** Anyone who can write to the disk can also write matching checksums. Signed volumes belong with verified boot, in M8.
- 508 bytes of contents in each sector do not line up with memory pages. A format for mapping files into memory would keep its checksums elsewhere.
- **User files need a different, writable format**, with its own decision. This one will not grow into it.
