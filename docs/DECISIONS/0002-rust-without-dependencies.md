# 0002: Rust, with no third-party code for now

**Status:** Accepted, 2026-12-29

## Context

The project needs memory safety, full control of low-level behaviour, and confidence in everything it ships.

## Decision

Write the loader and kernel in Rust with small sections of assembly. Use no third-party crates, including for UEFI bindings and page tables. Write tooling in Python, using only its standard library. Pin the stable toolchain.

## Consequences

- The software bill of materials is the Rust compiler and its core library.
- We maintain our own UEFI definitions. Compile-time checks verify their layout.
- C is not needed yet, so it is not in the build.
- Cryptography will be an exception: it must come from an independently reviewed implementation. That will need its own record.
