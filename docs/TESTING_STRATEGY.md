# Testing strategy

Tests run the actual operating system. Compiling is not evidence that something works.

| Level | What it covers | Where |
|---|---|---|
| Documents | Links and headings in every document; that each image is whole, and not there twice; that logo files match their drawing; and that each picture in the archive matches its original | `tools/assets.py` |
| Unit | Portable logic, on the host | `abi`, `boot/protocol`, `boot/elf`, `kernel/core`, `kernel/arch/x86_64/paging`, `text`, `user/console`, `user/display`, `user/desktop`, `user/fs`, `user/net` |
| Randomised | Corrupted kernel headers, program archives and ACPI tables; network frames; every pair of keyboard bytes; a volume with each of its bytes changed in turn; the frame allocator, page tables, heap and scheduling policy under random use | Same crates |
| Boot | The release kernel, repeated, with minimal and full CPU features, both APIC modes, RAM above 4 GiB, an older chipset, and devices behind a PCI bridge | `tools/ynot.py boot-test` |
| Fault injection | Twenty deliberate faults, each of which must be stopped and reported | Same |
| Stress | Every free frame is taken and overwritten, then the kernel must still work. This would expose memory reclaimed while still in use. Separately, 400 short-lived threads allocate, sleep and compute, and `init` runs 20 times without losing a page | Same |
| Isolation | A hostile program makes 28 attacks on the release kernel while another never gives up the processor. See [security](SECURITY_ARCHITECTURE.md#isolation-of-programs) | Same |
| Bad programs | Damaged archives, and an `init` that is missing, invalid, misplaced or failing | Same |
| Devices | A program reads every sector of a disk with known contents, tries bad requests, then checks a line typed on the keyboard. Runs with both interrupt modes | Same |
| File service | Listing and reading files of awkward sizes, paths that try to escape, bad requests, a client that never reads its answers, more clients than fit, four programs reading at once, and a damaged sector. Separately, a missing disk, a blank disk, a damaged volume, a disk that reports errors, and one that stops answering at boot or while the console is in use | Same |
| Network | The network service and a second machine written in Python (`tools/peer.py`): getting an address after a lost message, datagrams of many sizes, every port in use, a client that never reads, and an [attack](SECURITY_ARCHITECTURE.md#network-service). Both interrupt modes. Separately, the console with QEMU's own network, on a silent network, and without a card | Same |
| Program files | Programs loaded from a volume, and files that are damaged, invalid, too large, hostile or greedy for memory | Same |
| Stopping programs | In every state that a program can be in, more of them than can exist at once, and 20 times over without losing a page | Same |
| Shared memory | Rules kept and broken by a second program, memory that outlives its creator, every limit, and a program that takes all it can. Also with 128 MiB, and 20 times over without losing a page | Same |
| Console | A whole session at an emulated keyboard: every command, mistakes, Ctrl+C on a waiting and on a busy program, and programs that crash, flood the screen or try to erase it. What the screen shows is read from its pixels. Also on a small screen, without a keyboard, without a screen, and with a kernel crash | Same |
| Display | Pictures in front of each other, changed in part, and removed; text that is written while covered; and an [attack](SECURITY_ARCHITECTURE.md#display). Both interrupt modes. Separately, a program that draws from the console, whose pixels are calculated again in Python, on two screen sizes, during a kernel crash, without a screen, and without the display service | Same |
| Mouse | Movements that must add up exactly, clicks in order, and far more of both than anyone reads. Through the display service: entering, leaving, dragging, pictures that come and go below the pointer, and clients that break the rules. Both interrupt modes. Separately, a painting whose pixels are compared, and a machine without the controller | Same |
| Windows | Frames and titles, read from the pixels; keys, clicks, Alt+Tab, moving and closing; programs that try to take the keyboard back; and several programs at the console, which write while a line is being typed. Both interrupt modes | Same |
| Desktop | The background, compared with the original logo; tiles below the pointer; clicks that count and one that does not; starting programs while a line is being typed and while another program has the console; and the console without a desktop, without its list, and with programs in its place that break the rules or never end | Same |
| Loader rejection | Truncated and invalid kernels | Same |
| Reproducibility | Two builds in different directories give identical images | `tools/ynot.py repro` |

A boot test passes only if QEMU exits with the status the kernel chose **and** every expected message appears in the log. A hang, a reset or a missing message is a failure.

Isolation tests are checked too. When they were written, protections were removed in turn to confirm that a test noticed:

- the separation of kernel pages from program pages
- the range check and the write check on program pointers
- clearing the alignment flag on entry
- switching the address space, and the kernel stack, between threads
- the ban on floating-point and vector instructions. Vector instructions are blocked by two settings, and the test notices only when both are gone.

The device test was checked in the same way: it fails if the keyboard's interrupt or the disk's is cut off. So were the file service and handles in messages, by removing one protection at a time: dropping silent clients, closing unwanted handles, checking checksums, both rules about channel ends on their way, and closing unread handles. For program files: the launcher check, the ban on kernel addresses, and the memory kept for the kernel. The first version of that last test did not notice, and was corrected.

Stopping was checked by removing each of the four places that make it work: the check after an interrupt, the check while waiting, the check after a system call, and the wake. A fifth check, before a program first runs, only ends it sooner, and no test depends on it.

The console was checked by removing, in turn: stopping on Ctrl+C, cleaning program output, keeping the log off the screen, and giving the screen back after the console and in a crash.

The network was checked by breaking ten things in turn: waking the driver, giving buffers back to the card, its length limit, time limits, waiting for slow clients, closing ports, fragments, the UDP checksum, packets for others, and believing unasked ARP answers (on the host and in the system). The first version missed two, the length limit and the checksum, and the attack was extended until it noticed them.

Shared memory was checked by nine breakages: writable views, views of views, executable memory, translations that are not flushed, mappings that do not keep memory alive, not unmapping at the end, never releasing, no limit on the total, and no reserve for other programs. At first nothing noticed the last two. The first gap led to the reserve and to the test with 128 MiB, the second to a test that claims memory without mapping it.

The display was checked by thirteen breakages: parts, picture sizes and memory sizes that the driver or the service does not check (six), text drawn over a picture, text that does not come back, a crash report that leaves the picture, red and blue swapped, the wrong order of pictures, a picture that stays after its program, and keeping clients that do not read. The test noticed each. Four of them made the test tool itself fail when the emulator switched off, so it now reports that as a failed test, with the log.

The mouse was checked by eighteen breakages: six of the driver (direction, dropping when full, clicks that move, the interrupt, waking, and bytes that go to the keyboard), eight of the service (a pointer on the text screen, one that leaves a trail, pictures that go or come without the pointer being told, two kinds of wrong questions, the wrong picture, and a channel that stays open), and four of the rules in `user/display`. Three are noticed only by the unit tests. The first version missed the pointer on the text screen, and now writes new text after moving the mouse.

Windows were checked by twenty-four breakages: titles, sizes and places (four), which window is in front and hears the keys (eight), moving (two), the title and the cross (four), a closed window that stays on the screen, events in the wrong order, and four of the console, which shares its window with the programs it started. Two are noticed only by the unit tests. The first version missed two. A new picture could bring a window that was behind another to the front, and `exit` could leave programs running. The windows test now changes a picture behind another, and the console test ends while a program runs that never stops by itself.

The desktop was checked by seventeen breakages: eight of the background (a second one, a right that does not come back, sizes, the pointer, clicks that belong to windows, and drawing), four of the desktop itself (a click that ends elsewhere, starting too early, tiles that do not change, and a wallpaper in the wrong place), and five of how the console and `init` deal with it. The tests noticed each.

## Not covered yet

- Screens whose pixels are stored red first. QEMU only offers blue first.
- Drivers and speed of real graphics cards.

- Real networks. The service has only met QEMU's network and our own test machine.
- Renewing or losing an address in the running system. Only unit tests cover that.
- Physical hardware of any kind.
- Coverage-guided fuzzing. The randomised tests use fixed seeds.
- Performance. There is nothing meaningful to measure yet.
- Firmware that returns an unusual memory map, or that fails during `ExitBootServices`.
- Reproducibility across different host operating systems.
