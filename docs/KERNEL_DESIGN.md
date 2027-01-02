# Kernel design

**State: implemented**, and tested in QEMU, unless it says otherwise. See also the [diagrams](DIAGRAMS/CURRENT.md#2-kernel-subsystems).

## Virtual address space (x86-64, four-level paging)

| Range | Use | Permissions |
|---|---|---|
| Lower half | The running program: code and data from `0x40_0000`, shared memory from `0x100_0000_0000`, a 64 KiB stack ending at `0x7FFF_FFF0_0000` | Per segment, never both writable and executable |
| `0xFFFF_8000_0000_0000` + physical address | Direct map of physical memory, without the kernel image | Read, write, no execute |
| `0xFFFF_C000_0000_0000` and up | Device registers, uncached, with unmapped gaps | Read, write, no execute |
| `0xFFFF_D000_0000_0000`, 64 MiB at most | Kernel heap | Read, write, no execute |
| `0xFFFF_E000_0000_0000` | One scratch page for tests | As tested |
| `0xFFFF_F000_0000_0000` and up | Thread stacks: 32 KiB each, with 32 KiB unmapped below | Read, write, no execute |
| `0xFFFF_FFFF_8000_0000` and up | Kernel image, 4 KiB pages | Per segment, never both writable and executable |

The direct map covers at least 4 GiB and at most 512 GiB. Memory beyond that is ignored.

## Subsystems

### Boot hand-off (`boot/protocol`)

- **Invariant:** the kernel uses no field before `BootInfo::validate` succeeds.
- **Failure:** a mismatch is a panic on the serial port.

### Exceptions (`exceptions.rs`, `gdt.rs`)

- All 256 vectors have handlers. An interrupt nobody expects is reported and stops the kernel.
- Double fault, non-maskable interrupt and machine check each have their own stack, so they are reported even when the current stack is unusable.
- **Invariant:** only breakpoints and expected interrupts return. Everything else reports the registers and halts, unless a program caused it.

### Logging (`log.rs`)

- **Invariant:** logging never waits for a lock. If a fault interrupts a log write, the report goes to serial only.
- Serial output polls a bounded number of times, so broken hardware can slow the kernel but not hang it.

### Physical memory (`frames.rs`, `memory.rs`)

- Two bitmaps record which frames the allocator owns and which are in use.
- **Invariant:** a frame is handed out at most once until it is freed. A double free, or a free of memory that was never owned, returns an error and changes nothing.
- Memory below 1 MiB is never used.
- Allocation is a linear bitmap scan from a hint. That is adequate now and will be revisited when there is a workload to measure.

### Page tables (`paging/`, `paging.rs`)

- The kernel copies the loader's tables into its own memory at boot, then edits only its copies.
- **Invariant:** no page is ever writable and executable. The mapper refuses such a request.
- **Invariant:** a page is mapped at most once until it is unmapped. Remapping silently is an error.
- 2 MiB pages are split when part of one must change.
- Every unmap or permission change flushes the stale translation.

### Heap (`heap.rs`)

- First fit over an address-sorted free list. It grows by mapping frames, up to 64 MiB.
- Double frees, invalid frees and overwritten free-list nodes are detected and cause a panic, because continuing would spread the damage. Running out of memory is an ordinary error for callers that can handle it.
- Detection covers the first 24 bytes of a free block. A stray write further in is not noticed.

### Interrupts and timer (`interrupts.rs`)

- The local APIC timer runs at 100 Hz, calibrated at boot against the legacy PC timer. x2APIC mode is used where the processor has it.
- **Invariant:** interrupt handlers allocate nothing, and take only locks that mask interrupts.

### Threads (`scheduler.rs`, `thread.rs`, `stack.rs`)

- Round robin, with a 10 ms time slice. The policy is portable and tested on the host; only the switch itself is architecture code.
- A thread is ready, running, blocked, sleeping or exited. An idle thread runs when no other can.
- **Invariant:** a ready thread is in the queue exactly once. The timer handler never allocates, because the queue always has room for every thread.
- **Invariant:** a wake is never lost. Waking a thread that is still awake makes its next block return at once, so callers wait in a loop.
- Exited threads are released by a reaper thread, because a thread cannot free the stack it is standing on.
- The kernel uses no floating-point or vector registers, so a switch does not save any. Programs cannot use them either: the instructions are switched off, and a program that tries is stopped.
- A panic in any kernel thread stops the system. Kernel threads are not isolated from each other.

### Processes (`process.rs`, `user_space.rs`)

- A process is one program with one thread, its own page tables and its own handles.
- **Invariant:** the lower half of the address space belongs to programs and the upper half to the kernel. The mapper derives the user permission from the address, so no caller can expose a kernel page by mistake.
- Every address space shares the kernel's upper half. All its top-level entries exist before the first program does, so a later kernel mapping appears everywhere. The kernel refuses to map anything outside them.
- **Invariant:** the kernel never follows a program's pointer. It checks the range, looks each page up in the program's tables, and copies through the direct map.
- An exception in a program ends that program. Its handles close at once, which its peers notice, and the reaper releases its memory.
- A program that holds a handle to a process can stop it ([ADR 0013](DECISIONS/0013-stopping-programs.md)). A busy process ends at the next timer tick, and a waiting one is woken and ends.
- **Invariant:** a process ends only where it holds nothing in the kernel. Everything that waits on behalf of a program uses `block_unless_stopped`, and gives up when the program has been stopped.
- `init` and `files` come from the boot archive. Other programs are loaded from the system volume: a program reads the file and passes its contents to the kernel ([ADR 0012](DECISIONS/0012-loading-programs.md)).
- **Invariant:** the kernel copies a program file before checking it, so that nothing can change it in between. It copies one at a time.
- **Invariant:** starting a program leaves enough free memory for the kernel heap to grow to its limit, plus 4 MiB. Otherwise it fails.
- Limits: 32 processes, 128 handles each, 16 MiB of program image, 1 MiB for a program file.

### System calls (`syscall.rs`, `abi`)

- Programs use `int 0x80`. Entry goes through the same path as exceptions, on the thread's own kernel stack, with interrupts on during the call.
- There are seventeen calls: exit, log, channel, send, receive, close, start, load, wait, stop, poll, try-send, time, and four for shared memory. The `abi` crate documents them. They are not stable.
- **Invariant:** a program can act only on objects it holds a handle to. Starting programs needs a launcher handle, which only `init` receives. Writing to the log is the one exception, for debugging.
- Log text from programs is limited to printable ASCII and labelled with the program's name, so it cannot imitate the kernel.

### Channels (`channel.rs`)

- A channel has two ends. Each carries messages of up to 1 KiB, copied by the kernel, in order.
- Four messages can wait in each direction. After that, senders wait.
- When one end closes, the other can still read what was already sent, and then gets an error.
- A message can carry one handle, which moves to the receiver. If sending fails, the sender keeps it ([ADR 0010](DECISIONS/0010-handles-in-messages.md)).
- **Invariant:** a channel end that is on its way in a message has no handles in its own inbox. So ends cannot form a circle that nobody can reach, and closing one never goes more than one level deep.
- At most one handle waits in each direction. With the limits on messages and handles, that bounds what programs can make the kernel store.
- `poll` waits for up to 64 channels and processes, and reports every one that is ready. A process is ready once it has ended. It can wait with a time limit, which counts in timer ticks of 10 ms.

### Shared memory (`shared_memory.rs`, `claim.rs`, `user_space.rs`)

- Memory that a program creates, maps and gives to others through a handle ([ADR 0017](DECISIONS/0017-shared-memory.md)). A handle allows writing, or only reading.
- **Invariant:** it is released only when no handle and no mapping is left. An address space removes its shared mappings before it frees its own pages.
- **Invariant:** it is never executable, starts as zeros, and has unmapped memory after it.
- The kernel tells whoever maps it how large it is and whether it is writable, so nobody has to believe the sender.
- Only one thread at a time claims memory for programs, so free memory is not counted twice.
- Limits: 16 MiB each, 32 mappings for each program, and half of all memory, or 1 GiB if that is less, in total.

### File service (`user/fs`, `user/programs/src/bin/files.rs`)

- An isolated program, not part of the kernel. It reads a [read-only volume](DECISIONS/0011-read-only-volumes.md) from the disk that `init` gives it.
- A channel to it stands for one file or directory. Opening a path gives a new channel, and no path leads out of the directory it starts from.
- **Invariant:** the service never waits for a client. One that does not read its answers is dropped, and handles that nobody asked for are closed.
- **Failure:** a damaged sector gives an error for that request only. A disk without a volume, or with a damaged header, is refused.
- It ends once every client has gone. Up to 60 files and directories can be open at once.

### Network service (`user/net`, `user/programs/src/bin/network.rs`)

- An isolated program on the system volume ([ADR 0016](DECISIONS/0016-networking.md)). It speaks Ethernet, ARP, IPv4, ICMP echo, UDP and DHCP. `init` gives it the network card, and gives the channel to it to the console.
- A channel to it stands for the right to use the network, and one that it gives out stands for a UDP port. Up to 16 ports can be open.
- **Invariant:** it never waits for a client. A port that is not read loses datagrams, as networks may.
- **Invariant:** a packet is used only if every length and checksum is right, it is addressed to this machine, and it is not a fragment. The hardware address of another machine is learned only from an answer to our own question.
- Up to eight packets wait while the hardware address of their target is looked up.
- **Failure:** without a card it ends, and the console says that there is no network. Without a DHCP server it keeps asking, less and less often.

### Display service (`user/display`, `user/programs/src/bin/display.rs`)

- An isolated program on the system volume ([ADR 0018](DECISIONS/0018-display.md)). It puts the windows of other programs together into one picture of the whole screen. `init` gives it the display device, and gives the channel to it to the console.
- A channel that it gives out stands for the right to one window, or to the background. Up to 16 can be open, of which one can be the background.
- **Invariant:** the background is behind every window, never hears of keys, and can be asked for only on the service's first channel ([ADR 0021](DECISIONS/0021-desktop.md)).
- **Invariant:** the service draws the frame of every window, and whoever gave the right chose its title. The frame is always entirely on the screen, though other windows can cover it ([ADR 0020](DECISIONS/0020-windows.md)).
- **Invariant:** it never waits for a client. One that does not read its answers is dropped, and its picture with it.
- **Invariant:** it checks every size and position before it uses them, and never interprets pixels, because a client can change them at any time.
- **Failure:** without a screen, or with one that does not fit into 16 MiB, it ends. It gets the mouse and the keyboard only after it has said that it works, so without it the console uses the text screen and the keyboard itself.
- **Invariant:** keys go only to the window in front. Only a program's first picture comes to the front by itself.
- It draws the mouse pointer in front of everything ([ADR 0019](DECISIONS/0019-mouse.md)). `user/display` decides who may know about it, and where windows and their parts are.
- **Invariant:** a program hears of the pointer only while it is on that program's picture, or while a button that was pressed there is still held.
- A program asks for each event of the mouse or the keyboard and gets one answer. Until then, up to 32 are kept: movements replace each other, clicks and keys stay in order, and keys that do not fit are lost.

### Desktop (`user/desktop`, `user/programs/src/bin/desktop.rs`)

- An isolated program on the system volume ([ADR 0021](DECISIONS/0021-desktop.md)). `init` gives it the right to the background, the right to read the list of programs, and a channel to the console. It has nothing else.
- It draws the background and a tile for each program on the list, up to 16. `user/desktop` calculates the background, and decides what is a click.
- **Invariant:** it cannot start a program. It sends the console a name, and never waits for it.
- **Failure:** without it, everything else works. It ends with the console, and `init` stops it if it does not.

### Console (`user/console`, `user/programs/src/bin/console.rs`)

- An ordinary program on the system volume ([ADR 0014](DECISIONS/0014-text-console.md)). `init` starts it and gives it the launcher, the keyboard, the screen, the root directory, the network, the display and a channel to the desktop. It has a window if there is a display service, and otherwise the text screen.
- Up to eight programs run at once. Lines from those that `draw` started appear above the one being typed, with the program's name.
- **Invariant:** a program that it starts gets one channel, and with `draw` the right to a window. It cannot read files, use the network or see keys meant for others. It ends with the console at the latest.
- It starts the programs that the desktop asks for, as `draw` does. The line that is being typed stays.
- **Invariant:** it accepts only names from the desktop, and stops listening after anything else.
- **Invariant:** text from a program or a file loses its control characters before it is shown.
- After every line of output it looks at the keyboard, so Ctrl+C works however much a program writes.

### Device discovery (`acpi.rs`, `pci.rs`, `devices.rs`)

- ACPI tables tell the kernel about processors and interrupt routing. The kernel reads them only from memory that firmware marked as its own, and checks every length and checksum. A damaged table is skipped and counted.
- Tables that contain ACPI bytecode are not interpreted.
- PCI devices are found by following bridges from bus 0. Each bus is visited once, so faulty bridges cannot cause a loop.
- Discovery only reads. It does not change any device.

### Drivers (`ps2.rs`, `keyboard.rs`, `mouse.rs`, `virtio.rs`, `virtio_block.rs`, `virtio_net.rs`, `ioapic.rs`)

- Drivers run in the kernel, by [ADR 0009](DECISIONS/0009-where-drivers-run.md). Each has a thread that talks to one program over an ordinary channel, so the program cannot tell where the driver runs. `abi/src/devices.rs` defines the messages.
- A PCI driver states which devices it is for, how to start one, and what to do when it interrupts. The kernel gives it the first device that matches ([ADR 0015](DECISIONS/0015-pci-driver-interface.md)). Both virtio drivers share the code for queues.
- `init` gets the device channels. If a device is missing, its channel is already closed.
- Interrupt handlers only store what cannot wait and wake the driver's thread, which then runs at once unless a lock is held.
- Older devices interrupt through the I/O APIC. PCI devices use MSI-X, because routing their older interrupt lines would need an ACPI interpreter.
- **Failure:** a device that is missing or misbehaves at boot is logged, and the system runs without it. A disk that does not finish a request within five seconds is reset, so that it cannot write to memory later, and its channel closes.
- Keys arrive with their position and their character on a US keyboard. If nobody reads them, the kernel keeps 64 bytes and drops the rest.
- The mouse shares the controller and one interrupt with the keyboard, and either works without the other. It reports movement and buttons. If nobody reads them, movements are added up, and up to 16 clicks are kept. The sum and the last state of the buttons are always right.
- The text screen (`screen.rs`) draws printable ASCII, and can erase the last character and clear. The kernel log leaves the screen while a program uses it. A crash report takes the screen back, unless the crash happened while drawing.
- The display driver (`display.rs`) copies parts of one picture from shared memory to the screen, one row at a time, so that others can run in between. Programs never get the screen's own memory. While a picture is shown, the text screen remembers its text without drawing it.
- The disk is read-only, handles one request at a time, and returns at most 1 KiB for each.
- The network driver moves frames and never looks inside them. It drops those longer than 1 KiB, and those that its program does not take in time.

### Locks (`sync.rs`)

| Lock | While held | Use |
|---|---|---|
| `KernelLock` | No preemption | Everything, unless an interrupt handler needs the data |
| `InterruptLock` | No preemption, no interrupts | Data shared with interrupt handlers. Hold briefly |

- **Invariant:** no thread blocks while holding a lock. Trying to is a panic.
- Take locks in this order: process handles, channel, scheduler, stacks, heap, address space, frames.

## Known limitations

- One processor. The locks rely on that for never being contended, and need review before a second one is started.
- Every thread has the same priority, and waking sleepers takes time proportional to the number of threads.
- The limit on open files is shared by every client, so one program can use it up.
- Every read is copied three times and carries at most 1016 bytes, and the file service has no cache apart from the last sector.
- Stopping a process does not stop the ones it started, and `init` ending does not end the others. If nobody holds a handle to a process, it can no longer be stopped.
- Processes have one thread, and cannot ask for more private memory. One program can use up the shared memory of all.
- If the kernel heap runs out during a system call, the kernel panics. The limits above keep programs from causing that, but the calls should fail instead.
- Empty kernel page tables are not freed, and the heap never shrinks.
- The timer needs the legacy PC timer for calibration. Some recent machines may not have a working one.
- The direct map covers device memory and reserved ranges with ordinary cache attributes and relies on firmware's MTRR settings. That is fine in QEMU but must be revisited before testing on real hardware.
- ACPI tables are copied when they are read, but the originals are not reclaimed.
- Only the first 256 bytes of PCI configuration space are reachable. That is enough for the drivers planned so far.
- A driver serves one program at a time. Only the first virtio disk and the first network card are used, and the disk that the system starts from has no driver.
- Networks: no TCP, names, IPv6 or fragments, and no packets over 1010 bytes. Programs run from the console cannot use the network. An address is not checked for being in use by another machine.
- Every pixel is copied twice, by the processor. Nothing waits for the screen's refresh, so moving pictures can tear. Moving a window draws everything below it again. Windows have a fixed size.
- If the display service fails, the console ends too, because the service had the keyboard.
- The console cannot give programs files or arguments. It has no history, and output that has scrolled away is gone.
- Only US keyboard layout. No mouse wheel, and no USB apart from keyboards and mice that firmware presents as PS/2. A mouse that is connected later is not noticed.
- Only one processor is used, however many ACPI reports.
- Processors that start in five-level paging mode are refused.
