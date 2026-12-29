# Security architecture

## What is enforced today

Each of these is proved by a boot test that attempts the violation and checks that the processor stops it.

| Protection | Test |
|---|---|
| Kernel code is not writable | `write-text` |
| Kernel constants are not writable | `write-rodata` |
| The stack is not executable | `execute-stack` |
| The direct map is not executable | `execute-direct-map` |
| The heap is not executable | `execute-heap` |
| Kernel code has no writable alias | `write-kernel-alias` |
| Permission changes and unmapping take effect at once | `write-after-protect`, `read-after-unmap` |
| Double frees and overwritten free memory are detected | `heap-double-free`, `heap-corruption` |
| Unexpected interrupts stop the kernel | `unexpected-interrupt` |
| Null and low addresses are unmapped | `null-read`, `identity-read` |
| Stack overflow hits a guard page | `stack-overflow`, `thread-stack-overflow` |
| Malformed kernel images are refused | two loader tests, plus unit tests |

SMEP, SMAP and UMIP are switched on where the processor has them. The tests confirm that they are on, but nothing can exercise them until user mode exists.

## What is not enforced

- **No verified boot.** Anyone who can write to the boot partition can replace the kernel or its command line. The parser checks that a kernel is well formed, not that it is authentic.
- No user mode, and so no process isolation, permissions or sandbox.
- No address-space layout randomisation. The kernel address is fixed.
- No stack canaries.
- Heap checks catch accidents. They use a fixed key, so they would not stop an attacker who can already write to kernel memory.
- No mitigations for speculative-execution attacks.
- No IOMMU protection against malicious devices.
- No encryption, user identity, secure update or audit log.

## Threat model

**Assets, in time:** user data, credentials and keys, the integrity of the system, and availability.

| Threat | Planned response | Milestone |
|---|---|---|
| Malicious application | Isolated address spaces, checked system calls, per-application permissions | M3, M6 |
| Memory corruption in the kernel | Rust, W^X, guard pages, overflow checks, fuzzing | From M1 |
| Malicious file, packet or device input | Strict parsers, fuzzed on the host | From M1 |
| Tampering with boot files | UEFI Secure Boot, signed kernel and command line | M8 |
| Malicious or downgraded update | Signed atomic updates with rollback protection | M8 |
| Stolen device | Storage encryption with hardware-backed keys | M8 |
| Malicious peripheral | IOMMU isolation | After M4 |
| Compromised build or dependency | Pinned toolchain, no third-party code, reproducible builds | From M0 |

**Out of scope for now:** attackers with physical access to a running machine, and compromised firmware or processors.

## Rules

- Use independently reviewed cryptography. Never design our own.
- Every parser of external data needs tests with truncated and corrupted input.
- Fault injection exists only behind a build feature. The test suite checks that the release kernel does not contain it.
- Signing keys never enter the repository.
