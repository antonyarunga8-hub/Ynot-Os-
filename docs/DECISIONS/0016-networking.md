# 0016: Networking

**Status:** Accepted, 2026-12-30

## Context

M4 asks for a networking foundation. Network data comes from strangers, so the code that interprets it is the most exposed in the system. A message between programs holds at most 1 KiB, but an Ethernet frame can hold 1514 bytes.

## Decision

- **The driver only moves frames.** It runs in the kernel and never looks inside them.
- **The protocols run in an isolated program**, `network`, loaded from the system volume. A mistake there cannot reach the kernel. Its logic is a separate crate without unsafe code, tested on the host.
- **It speaks Ethernet, ARP, IPv4, ICMP echo, UDP and DHCP.** That is enough to get an address, to find out whether a machine answers, and to exchange data.
- **A channel to the service is the right to use the network.** `init` gives it to the console only. The console does not pass it on.
- **A UDP port is a channel too.** The holder can use that port, and nothing else.
- **Frames are limited to 1 KiB**, so our packets hold at most 1010 bytes. Longer frames are dropped. IPv4 guarantees only 576 bytes, so correct protocols cope.
- **Programs can wait with a time limit, and read a clock** that counts milliseconds since boot. Without that, nothing could notice that an answer did not come.

## Alternatives

- **Protocols in the kernel**, as most systems do. Faster, but it puts the most exposed code in the most trusted place.
- **Larger messages.** They would raise the memory that programs can make the kernel hold. Sharing memory is the better answer, and graphics will need it anyway.
- **An existing network stack.** That would be our first outside dependency, for a part that we want to own.
- **TCP and DNS now.** They need random numbers that outsiders cannot guess, and we have no source of them yet.

## Consequences

- **Nothing on the network is authenticated or encrypted.** Anyone on the same network can answer in place of the DHCP server or of any machine.
- Transaction numbers and ports can be guessed, for lack of random numbers.
- A machine that sends only full-sized frames cannot reach us.
- Lost frames are not sent again, except for ARP and DHCP.
- The clock lets programs measure time, which helps some attacks. The processor's own counter already allowed that.
