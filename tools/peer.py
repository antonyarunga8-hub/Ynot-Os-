"""The only other machine on a test network, connected straight to QEMU's
network card. It gives out an address, answers, and attacks when asked to.

It shares no code with Ynot OS, so a misunderstanding of a protocol shows.
"""

import random
import socket
import struct
import threading
import time

OUR_MAC, EVERYONE = bytes.fromhex("0200000000aa"), b"\xff" * 6
EVIL_MAC = bytes.fromhex("020000000066")
OUR_IP, GUEST_IP = bytes([10, 7, 0, 1]), bytes([10, 7, 0, 20])
ECHO, ATTACK, FLOOD = 7, 666, 700
# The options that only our own DHCP client sends. Firmware may ask too.
YNOT_OPTIONS = bytes([57, 2, 2, 64, 55, 2, 1, 3, 255])


def checksum(data: bytes) -> int:
    data += b"\0" * (len(data) % 2)
    total = sum(struct.unpack(f">{len(data) // 2}H", data))
    while total >> 16:
        total = (total & 0xFFFF) + (total >> 16)
    return ~total & 0xFFFF


def ip(source: bytes, target: bytes, protocol: int, payload: bytes, flags: int = 0,
       length: int | None = None, start: int = 0x45) -> bytes:
    header = struct.pack(">BBHHHBBH4s4s", start, 0, length or 20 + len(payload), 1, flags, 64,
                         protocol, 0, source, target)
    return header[:10] + struct.pack(">H", checksum(header)) + header[12:] + payload


def udp(source: bytes, target: bytes, ports: tuple[int, int], data: bytes,
        length: int | None = None, wrong: int = 0) -> bytes:
    length = length or 8 + len(data)
    header = struct.pack(">HHHH", *ports, length, 0)
    total = checksum(source + target + struct.pack(">BBH", 0, 17, length) + header + data)
    total = (total or 0xFFFF) ^ wrong
    return ip(source, target, 17, header[:6] + struct.pack(">H", total) + data)


def arp(kind: int, mac: bytes, address: bytes, to_mac: bytes, to_address: bytes) -> bytes:
    return struct.pack(">HHBBH", 1, 0x0800, 6, 4, kind) + mac + address + to_mac + to_address


def echo_request(contents: bytes) -> bytes:
    message = b"\x08\0\0\0" + contents
    return message[:2] + struct.pack(">H", checksum(message)) + message[4:]


class Peer:
    def __init__(self) -> None:
        self.socket = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        self.socket.bind(("127.0.0.1", 0))
        self.socket.settimeout(0.2)
        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as probe:
            probe.bind(("127.0.0.1", 0))
            self.qemu = probe.getsockname()
        self.guest = b""
        self.ignored = 0
        self.report: list[str] = []
        self.stopping = False
        self.thread = threading.Thread(target=self.run, daemon=True)
        self.thread.start()

    def options(self) -> list[str]:
        """QEMU options for a network card that is connected to this."""
        ours, theirs = self.socket.getsockname()[1], self.qemu[1]
        return ["-netdev", "dgram,id=net,local.type=inet,local.host=127.0.0.1,"
                f"local.port={theirs},remote.type=inet,remote.host=127.0.0.1,remote.port={ours}",
                "-device", "virtio-net-pci,netdev=net"]

    def stop(self) -> str:
        self.stopping = True
        self.thread.join()
        self.socket.close()
        return "".join(f"[peer ] {line}\n" for line in self.report)

    def note(self, line: str) -> None:
        if line not in self.report:
            self.report.append(line)

    def run(self) -> None:
        while not self.stopping:
            try:
                frame = self.socket.recv(65536)
            except (TimeoutError, ConnectionResetError):
                continue
            try:
                self.receive(frame)
            except Exception as error:  # shown in the test's log
                self.note(f"PEER FAILED: {error!r}")

    def send(self, payload: bytes, kind: int = 0x0800, to: bytes | None = None,
             source: bytes = OUR_MAC) -> None:
        self.raw((to or self.guest) + source + struct.pack(">H", kind) + payload)

    def raw(self, frame: bytes) -> None:
        self.socket.sendto(frame, self.qemu)

    def receive(self, frame: bytes) -> None:
        to, source, kind, payload = frame[:6], frame[6:12], frame[12:14], frame[14:]
        if to[0] & 1 and to != EVERYONE:
            return  # for a group, which only firmware sends to
        if to == EVIL_MAC and kind == b"\x08\x06":
            return  # answering whoever asks is right, but believing them is not
        if to not in (OUR_MAC, EVERYONE):
            self.note(f"a frame for a stranger: {frame.hex()}")
        elif kind == b"\x08\x06":
            self.receive_arp(payload)
        elif kind == b"\x08\0" and payload[0] == 0x45:
            length, = struct.unpack(">H", payload[2:4])
            if checksum(payload[:20]) or len(payload) < length:
                self.note(f"a bad IP header: {payload.hex()}")
                return
            self.receive_ip(source, payload[12:16], payload[9], payload[:length])

    def receive_arp(self, message: bytes) -> None:
        kind, mac, address, target = message[7], message[8:14], message[14:18], message[24:28]
        if kind == 1 and target == OUR_IP:
            self.send(arp(2, OUR_MAC, OUR_IP, mac, address), 0x0806, to=mac)
        elif kind == 2 and (mac, address, target) == (self.guest, GUEST_IP, OUR_IP):
            self.note("the guest answered ARP")

    def receive_ip(self, mac: bytes, address: bytes, protocol: int, packet: bytes) -> None:
        payload = packet[20:]
        if protocol == 1:
            if checksum(payload):
                self.note("a bad ICMP checksum")
            elif payload[0] == 8:
                reply = b"\0\0" + struct.pack(">H", checksum(b"\0\0\0\0" + payload[4:])) + payload[4:]
                self.send(ip(OUR_IP, address, 1, reply))
            elif payload[0] == 0 and payload[4:] == b"\x12\x34\0\1" + b"z" * 900:
                self.note("the guest answered a ping")
            return
        if protocol != 17:
            return
        source, target, length, total = struct.unpack(">HHHH", payload[:8])
        context = packet[12:20] + struct.pack(">BBH", 0, 17, length)
        if length != len(payload) or total == 0 or checksum(context + payload):
            self.note(f"a bad UDP packet: {payload.hex()}")
        elif target == 67:
            self.serve_dhcp(mac, payload[8:])
        elif target == ECHO:
            self.send(udp(OUR_IP, address, (ECHO, source), payload[8:]))
        elif target == FLOOD:
            for index in range(100):
                self.send(udp(OUR_IP, address, (FLOOD, source), b"flood"))
                time.sleep(0.002)
            self.note("the flood is over")
        elif target == ATTACK:
            self.attack(source)

    def dhcp(self, request: bytes, kind: int, address: bytes, server: bytes = OUR_IP) -> bytes:
        reply = b"\x02" + request[1:16] + address + bytes(8) + request[28:236]
        reply += b"\x63\x82\x53\x63" + bytes([53, 1, kind, 54, 4]) + server
        reply += bytes([1, 4, 255, 255, 255, 0, 3, 4]) + OUR_IP + bytes([51, 4, 0, 0, 14, 16, 255])
        return udp(server, b"\xff" * 4, (67, 68), reply)

    def serve_dhcp(self, mac: bytes, request: bytes) -> None:
        if YNOT_OPTIONS not in request:
            return
        kind = request[242]
        if kind == 1:
            # The first one is lost, so the guest has to ask again.
            self.ignored += 1
            if self.ignored > 1:
                self.send(self.dhcp(request, 2, GUEST_IP), to=EVERYONE)
        elif kind == 3 and GUEST_IP in request[240:]:
            self.guest, self.request = mac, request
            self.send(self.dhcp(request, 5, GUEST_IP), to=EVERYONE)
            time.sleep(0.2)
            self.send(arp(1, OUR_MAC, OUR_IP, bytes(6), GUEST_IP), 0x0806, to=EVERYONE)
            self.send(ip(OUR_IP, GUEST_IP, 1, echo_request(b"\x12\x34\0\1" + b"z" * 900)))
            self.note("the guest got its address")

    def attack(self, port: int) -> None:
        """Nothing here may reach the client, whose port this is."""
        def evil(**changes) -> bytes:
            return udp(OUR_IP, GUEST_IP, (ATTACK, port), b"EVIL", **changes)
        good = evil()
        inside = good[20:]
        stranger = bytes([10, 7, 0, 21])
        packets = [
            evil(wrong=1), evil(wrong=0x5A5A), evil(length=7), evil(length=13), evil(length=60000),
            ip(OUR_IP, GUEST_IP, 17, inside, flags=0x2000),
            ip(OUR_IP, GUEST_IP, 17, inside, flags=1),
            ip(OUR_IP, GUEST_IP, 17, inside, length=len(good) + 1),
            ip(OUR_IP, GUEST_IP, 17, inside, length=10),
            ip(OUR_IP, GUEST_IP, 17, inside, start=0x44),
            ip(OUR_IP, GUEST_IP, 17, inside, start=0x4F),
            ip(OUR_IP, GUEST_IP, 17, inside, start=0x65),
            good[:10] + b"\0\0" + good[12:],
            udp(OUR_IP, stranger, (ATTACK, port), b"EVIL"),
            udp(OUR_IP, b"\xff" * 4, (ATTACK, port), b"EVIL"),
            udp(OUR_IP, GUEST_IP, (ATTACK, port + 1), b"EVIL"),
            udp(GUEST_IP, GUEST_IP, (ATTACK, port), b"EVIL"),
            udp(bytes([224, 0, 0, 1]), GUEST_IP, (ATTACK, port), b"EVIL"),
            udp(bytes(4), GUEST_IP, (ATTACK, port), b"EVIL"),
            # From another server, for another request, and another address.
            self.dhcp(self.request, 6, bytes(4), server=stranger),
            self.dhcp(self.request[:4] + b"evil" + self.request[8:], 6, bytes(4)),
            self.dhcp(self.request, 5, stranger),
        ]
        for packet in packets:
            self.send(packet)
            time.sleep(0.01)
        self.send(good, to=bytes.fromhex("020000000077"))
        # Correct, but in a frame that is too long for us.
        self.send(good + bytes(1100))
        # Too long for us, and longer than Ethernet allows.
        for length in (1003, 1472, 1600, 9000):
            self.send(udp(OUR_IP, GUEST_IP, (ATTACK, port), b"E" * length))
        # A liar who claims to be this machine.
        lie = arp(2, EVIL_MAC, OUR_IP, self.guest, GUEST_IP)
        self.send(lie, 0x0806, source=EVIL_MAC)
        self.send(arp(1, EVIL_MAC, OUR_IP, bytes(6), GUEST_IP), 0x0806, to=EVERYONE, source=EVIL_MAC)
        # Damaged at random, always in the same way. The data is damaged as well,
        # so that nothing correct gets through by chance.
        chance = random.Random(1)
        samples = [evil(wrong=1), lie, *packets]
        for index in range(3000):
            frame = bytearray(self.guest + OUR_MAC + b"\x08" + bytes([chance.choice([0, 6])]))
            frame += chance.choice(samples)
            for _ in range(chance.randrange(1, 5)):
                frame[chance.randrange(12, len(frame))] = chance.randrange(256)
            # Never empty, which QEMU takes for the end of the connection.
            self.raw(bytes(frame[:chance.randrange(1, len(frame) + 1)]))
            if index % 50 == 0:
                time.sleep(0.01)
        time.sleep(1)
        self.send(udp(OUR_IP, GUEST_IP, (ATTACK, port), b"survived"))
        self.note("the attack is over")
