# Security architecture

**State: isolation is implemented**, and tested in QEMU. Everything about keys, identity and updates is planned. See also the [diagram](DIAGRAMS/CURRENT.md#6-security-and-privilege).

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

### Isolation of programs

A test image replaces `init` with a program that starts a hostile one 28 times, each time with a different attack, against the unmodified release kernel. It runs with and without SMEP, SMAP and UMIP.

| A program cannot | Attacks |
|---|---|
| Read, write or execute kernel memory | `read-kernel`, `read-direct-map`, `write-kernel`, `execute-kernel` |
| Change its own code or execute its data | `write-code`, `write-constant`, `execute-stack`, `execute-data` |
| Run past its stack or use a null pointer | `stack-overflow`, `above-stack`, `read-null` |
| Use privileged instructions, I/O ports or kernel interrupts | `halt`, `mask-interrupts`, `port-io`, `read-cr3`, `write-msr`, `load-tables`, `fake-timer` |
| Use processor state that the kernel does not save | `vector-registers`, `x87` |
| Bring down the kernel by crashing | `divide`, `invalid-opcode`, `breakpoint`, `single-step` |
| Make the kernel read or write the wrong memory, or use a handle it does not hold | `system-calls`: 50 calls with bad arguments |
| Weaken the kernel through its flags or stack pointer | `alignment-flag`, `wild-stack` |
| Use up handles or processes without limit | `handles`, and starting programs until refused |
| Keep the processor for itself | `spin`, which runs for the whole test |
| See or change another program's memory or registers | `memory`, `registers` |
| Lose, copy or leak a handle by sending it, or put channels inside each other | `transfers`, in the test program itself |
| Imitate the kernel in the log | `forge-log` |

SMEP and SMAP are a second line of defence for mistakes in the kernel. The tests confirm that they are on, but no test makes the kernel misuse program memory on purpose.

### File service

A second test image uses the release file service as good and bad clients would. A program that is given a directory cannot reach anything outside it, malformed requests are refused, a client that never reads its answers is dropped, and a damaged sector is reported and never returned as data.

### Network service

Another test image connects the release network service to a second machine, written separately in Python, which attacks it. It sends packets with wrong checksums, lengths, addresses and headers, fragments, frames that are too long, false DHCP and ARP answers, a flood, and 3000 frames that are damaged at random. None may reach a program, change the machine's address or stop the service. On the host, the protocols also get 200,000 damaged frames.

### Program files

The same image loads program files that are cut short, have each byte of their headers changed in turn, ask for kernel addresses, or ask for memory that is writable and executable. None may harm the kernel. It also checks that loading needs a launcher handle, and that programs which claim as much memory as they can leave enough for the kernel.

### Stopping programs

A program cannot refuse to be stopped. A third test image stops programs while they calculate, call the kernel without pause, wait in each possible way, or have not run yet. It checks that their peers notice, that others are not disturbed, and that no memory is lost. Only a program that holds a handle to a process can stop it.

### Shared memory

A test image shares memory with a program that keeps the rules, then with ones that do not. They cannot write through a handle that only allows reading, or have the kernel do it for them. They cannot execute shared memory, reach past its end, use it after giving it back, or reach it without mapping it. Nobody can take it away from someone who is using it, old contents never come back, and a program that takes all it can get leaves enough for others to start and work.

### Display

A test image uses the display driver and the release display service well and badly. It asks for parts outside the picture, sizes that overflow, pictures larger than their memory, and nonsense, opens more pictures than allowed, and never reads its answers. None may stop the driver or the service, or change what others show. The test compares the pixels on the emulated screen with what should be there. Programs run with `run` get no display, and a kernel crash report replaces any picture.

A second test image does the same for the mouse. A program must hear nothing of what happens on the pictures of others, including a drag that crosses its own. Programs that ask for events in a wrong way lose that channel, and one that never asks holds nobody up.

A third is about windows. Titles that cannot be read are refused. Keys reach only the window in front, a program that hides its picture and shows another does not get the keyboard back, and the frame stays on the screen however far a window is dragged. A window closes without the help of its program, but not if the button is let go somewhere else. Nobody else can become the background while there is one, and it neither hears keys nor covers a window.

## What is not enforced

- **Volumes are not authenticated.** Their checksums detect accidents. Anyone who can write to the disk can replace its contents and the checksums too, **including the programs on it**. One of them is the console, which gets the keyboard, the screen and the right to start programs. The kernel itself still limits it like any program.
- **The network is not trustworthy.** Nothing on it is authenticated or encrypted. Anyone on the same network can answer in place of the DHCP server, the gateway or any other machine. Ports and transaction numbers can be guessed, because the system has no source of random numbers.
- **A picture can still imitate anything inside its frame**, even another window with a title of its own. Only the outermost frame is drawn by the system, and people have to know that. Its title is the name of a program's file, and says nothing about who made it.
- The display service can see every picture, every key and all that the mouse does. A program that appears just before a click or a key gets it, because its first picture comes to the front.
- There is no firewall. Closed ports ignore what they get, and the machine answers pings.
- **No verified boot.** Anyone who can write to the boot partition can replace the kernel or its command line. The parser checks that a kernel is well formed, not that it is authentic.
- No permissions beyond handles, no users, and no resource accounting apart from fixed limits. One program can use up all shared memory. A program can use as much processor time as the scheduler gives it.
- `SGDT` and similar instructions reveal kernel addresses to programs on processors without UMIP.
- No address-space layout randomisation. The addresses of the kernel and of programs are fixed.
- No stack canaries.
- Heap checks catch accidents. They use a fixed key, so they would not stop an attacker who can already write to kernel memory.
- **No mitigations for speculative-execution attacks.** The kernel stays mapped while programs run, so on processors with flaws such as Meltdown a program could read all memory.
- No IOMMU protection against malicious devices. A device, or a bug in a driver, can write to any memory.
- Drivers run in the kernel and are trusted completely.
- **No login.** Whoever is at the keyboard can read the whole volume, run every program on it and use the network.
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
