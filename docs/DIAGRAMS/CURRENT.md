# Current architecture

Everything with a solid border is implemented and tested in QEMU. Dashed parts are planned.

1. [The whole system](#1-the-whole-system)
2. [Kernel subsystems](#2-kernel-subsystems)
3. [Starting the system](#3-starting-the-system)
4. [Memory](#4-memory)
5. [Processes and scheduling](#5-processes-and-scheduling)
6. [Security and privilege](#6-security-and-privilege)
7. [Drivers](#7-drivers)
8. [Files](#8-files)
9. [Network](#9-network)
10. [Windows and the desktop](#10-windows-and-the-desktop)

## 1. The whole system

```mermaid
flowchart TB
    classDef planned stroke-dasharray: 5 5
    subgraph programs["Programs, each isolated"]
        console[Console]
        paint[Paint, mandelbrot,<br>primes, echo]
        desktop[Desktop]
        apps[Installed applications]:::planned
    end
    subgraph services["Services, each isolated"]
        init[init]
        files[Files]
        network[Network]
        display[Display]
    end
    subgraph kernel["Kernel"]
        calls[System calls, handles, channels,<br>shared memory]
        core[Scheduler, memory,<br>processes]
        drivers[Drivers]
    end
    boot[UEFI boot loader]
    machine[x86-64 machine, in QEMU]
    programs <-->|messages| services
    programs --> calls
    services --> calls
    calls --- core
    calls --- drivers
    drivers --> machine
    boot -->|loads and enters| kernel
```

More: [master architecture](../MASTER_ARCHITECTURE.md).

## 2. Kernel subsystems

```mermaid
flowchart LR
    subgraph arch["kernel/arch/x86_64"]
        entry[Entry and exceptions]
        interrupts[APIC, timer,<br>I/O APIC]
        paging[Page tables]
        process[Processes and<br>user memory]
        syscall[System calls]
        discovery[ACPI and PCI]
        drivers[Drivers]
        log[Log and<br>crash report]
    end
    subgraph core["kernel/core: no hardware, tested on the host"]
        frames[Frame allocator]
        heap[Heap]
        scheduler[Scheduling policy]
        handles[Handle table]
        channels[Channels]
    end
    entry --> syscall --> process
    syscall --> handles & channels
    interrupts --> scheduler
    process --> paging --> frames
    heap --> paging
    discovery --> drivers --> channels
    entry --> log
```

More: [kernel design](../KERNEL_DESIGN.md).

## 3. Starting the system

```mermaid
sequenceDiagram
    participant F as UEFI firmware
    participant L as Boot loader
    participant K as Kernel
    participant I as init
    participant S as Services
    participant C as Console
    F->>L: starts BOOTX64.EFI
    L->>L: reads and checks the kernel, builds page tables
    L->>K: leaves boot services, enters with interrupts off
    K->>K: checks the hand-off, tests exceptions, memory, timer and scheduler
    K->>K: reads ACPI, lists PCI devices, starts drivers
    K->>I: starts the first program
    I->>S: starts files, then loads network and display from the volume
    S-->>I: display says that it works
    I->>S: gives it the mouse and the keyboard
    I->>C: starts the console and gives it what it may use
```

## 4. Memory

```mermaid
flowchart TB
    subgraph space["Every address space"]
        direction TB
        lower["Lower half: one program<br>code, data, shared memory, stack"]
        direct["Direct map of physical memory<br>never executable"]
        devices[Device registers]
        kheap["Kernel heap, 64 MiB at most"]
        stacks[Thread stacks with guard pages]
        image["Kernel image<br>never writable and executable"]
    end
    frames[Frame allocator: two bitmaps]
    tables["Page tables<br>refuse writable and executable"]
    shared["Shared memory objects<br>half of all memory at most"]
    frames --> tables --> space
    frames --> shared -->|mapped through a handle| lower
```

The upper half is the same in every address space. Nothing is swapped to a disk.

## 5. Processes and scheduling

```mermaid
stateDiagram-v2
    [*] --> Ready: start or load
    Ready --> Running: its turn
    Running --> Ready: 10 ms are over
    Running --> Blocked: waits for a message, a process or a device
    Running --> Sleeping: waits for a time
    Blocked --> Ready: woken
    Sleeping --> Ready: time is over
    Running --> Exited: exits, faults or is stopped
    Blocked --> Ready: stopped, and then ends
    Exited --> [*]: the reaper frees its memory
```

One processor, round robin, one thread for each process, and no priorities.

## 6. Security and privilege

```mermaid
flowchart TB
    subgraph ring3["User mode: may do nothing without a handle"]
        init["init<br>gets every right at the start"]
        console["Console<br>launcher, files, network, display"]
        program["A program<br>one channel, and a window if it was given one"]
        init -->|passes on| console -->|passes on less| program
    end
    gate{{"int 0x80<br>checks every address and handle"}}
    subgraph ring0["Kernel mode: trusted completely"]
        kernel[Kernel]
        drivers[Drivers]
    end
    hardware["Hardware<br>no protection against malicious devices"]
    ring3 --> gate --> kernel
    kernel --- drivers --> hardware
```

What is not enforced is as important: [security architecture](../SECURITY_ARCHITECTURE.md#what-is-not-enforced).

## 7. Drivers

```mermaid
flowchart LR
    subgraph hardware["Emulated hardware"]
        ps2[PS/2 controller]
        vblk[Virtio disk]
        vnet[Virtio network card]
        fb[Framebuffer]
    end
    subgraph kernel["Kernel: one thread for each driver"]
        keyboard[Keyboard]
        mouse[Mouse]
        disk["Disk, read-only"]
        card[Network card]
        screen[Text screen]
        disp[Display]
    end
    subgraph user["Programs"]
        displaysvc[Display service]
        filesvc[File service]
        netsvc[Network service]
        fallback[Console, without a display service]
    end
    ps2 -->|one interrupt| keyboard & mouse
    vblk -->|MSI-X| disk
    vnet -->|MSI-X| card
    screen & disp --> fb
    keyboard & mouse --> displaysvc
    displaysvc --> disp
    disk --> filesvc
    card <--> netsvc
    keyboard -.-> fallback -.-> screen
```

Arrows into programs are channels, so a driver could move out of the kernel without its program noticing ([ADR 0009](../DECISIONS/0009-where-drivers-run.md)).

## 8. Files

```mermaid
flowchart LR
    build["tools/ynot.py<br>builds the volume"] --> volume[("System volume<br>checksums, read-only")]
    volume --> driver[Disk driver] -->|sectors| service["File service<br>checks every sector"]
    service -->|"a channel for each<br>open file or directory"| init & console[Console]
    console -->|program file| load["Kernel: load"]
```

Nothing can be written, and the checksums find accidents, not attacks.

## 9. Network

```mermaid
flowchart TB
    console["Console: network, ping"] --> service
    subgraph service["Network service"]
        udp[UDP ports] & icmp[Ping] & dhcp[DHCP client] --> ip[IPv4]
        ip --> arp[ARP] --> ethernet[Ethernet]
        ip --> ethernet
    end
    service <-->|frames| driver[Network driver] <--> card[Virtio card]
```

No TCP, names, IPv6 or encryption.

## 10. Windows and the desktop

```mermaid
flowchart LR
    program[Program] -->|draws| shared[("Shared memory")]
    shared -->|reads| service
    program <-->|"show, and next event"| service["Display service<br>draws frames, titles and the pointer"]
    service -->|whole screen| whole[("Shared memory")] --> driver[Display driver] --> screen[Framebuffer]
    input[Mouse and keyboard] --> service
    desktop[Desktop] -->|background| service
    desktop -->|name of a program| console[Console] -->|starts| program
```

Keys go to the window in front. Programs hear of the mouse only on their own picture ([ADR 0020](../DECISIONS/0020-windows.md)). The desktop cannot start anything itself ([ADR 0021](../DECISIONS/0021-desktop.md)).
