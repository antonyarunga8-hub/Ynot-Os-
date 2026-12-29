# 0001: Modular monolithic kernel

**Status:** Accepted, 2026-12-29

## Context

A monolithic kernel is simpler to bring up but trusts more code. A microkernel isolates better but needs mature IPC before anything else works.

## Decision

Start with a monolithic kernel divided into modules with narrow interfaces. Keep portable logic separate from architecture code.

## Consequences

- Early progress does not depend on an IPC design.
- Until services move out, a bug in any driver can compromise the whole kernel. Drivers should be written so that they can move.
