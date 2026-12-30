"""Deterministic disk images: a GPT disk with a FAT16 EFI system partition, and
the read-only volume that holds the system's files.

The same input files always give the same bytes: identifiers and timestamps are
fixed, and nothing from the host leaks in.
"""

import re
import struct
import uuid
import zlib

SECTOR = 512
IMAGE_SECTORS = 64 * 2048  # 64 MiB
PARTITION_START = 2048
PARTITION_SECTORS = IMAGE_SECTORS - 2 * PARTITION_START

SECTORS_PER_CLUSTER = 4
CLUSTER = SECTORS_PER_CLUSTER * SECTOR
RESERVED_SECTORS = 4
FAT_SECTORS = 128
ROOT_ENTRIES = 512
FIXED_DATE = 0x0021  # 1980-01-01, the FAT epoch

ESP_TYPE = uuid.UUID("c12a7328-f81f-11d2-ba4b-00a0c93ec93b")
DISK_ID = uuid.UUID("594e4f54-0000-4000-8000-000000000001")
PARTITION_ID = uuid.UUID("594e4f54-0000-4000-8000-000000000002")


def _short_name(name: str) -> bytes:
    stem, _, extension = name.partition(".")
    if not (0 < len(stem) <= 8 and len(extension) <= 3 and name == name.upper()):
        raise ValueError(f"not an upper-case 8.3 name: {name!r}")
    return stem.ljust(8).encode("ascii") + extension.ljust(3).encode("ascii")


def _entry(name: bytes, cluster: int, size: int, directory: bool) -> bytes:
    attributes = 0x10 if directory else 0x20
    return struct.pack("<11sBBBHHHHHHHI", name, attributes, 0, 0, 0, FIXED_DATE,
                       FIXED_DATE, 0, 0, FIXED_DATE, cluster, size)


class _Fat16:
    def __init__(self) -> None:
        self.fat = [0xFFF8, 0xFFFF]
        self.data = bytearray()
        overhead = RESERVED_SECTORS + 2 * FAT_SECTORS + ROOT_ENTRIES * 32 // SECTOR
        self.clusters = (PARTITION_SECTORS - overhead) // SECTORS_PER_CLUSTER
        # The cluster count is what defines a volume as FAT16.
        assert 4085 <= self.clusters < 65525
        assert (self.clusters + 2) * 2 <= FAT_SECTORS * SECTOR

    def _store(self, content: bytes) -> int:
        """Stores a cluster chain and returns its first cluster (0 if empty)."""
        if not content:
            return 0
        first = len(self.fat)
        count = -(-len(content) // CLUSTER)
        if first + count > self.clusters + 2:
            raise ValueError("files do not fit in the EFI system partition")
        self.fat += [first + i + 1 for i in range(count - 1)] + [0xFFFF]
        self.data += content.ljust(count * CLUSTER, b"\0")
        return first

    def _directory(self, tree: dict, parent: int) -> int:
        # Reserve this directory's cluster first: children point back to it.
        own = self._store(b"\0" * CLUSTER)
        entries = _entry(b".".ljust(11), own, 0, True)
        entries += _entry(b"..".ljust(11), parent, 0, True)
        entries += self._entries(tree, own)
        if len(entries) > CLUSTER:
            raise ValueError("too many files in one directory")
        offset = (own - 2) * CLUSTER
        self.data[offset:offset + len(entries)] = entries
        return own

    def _entries(self, tree: dict, own: int) -> bytes:
        out = b""
        for name in sorted(tree):
            node = tree[name]
            if isinstance(node, dict):
                out += _entry(_short_name(name), self._directory(node, own), 0, True)
            else:
                out += _entry(_short_name(name), self._store(node), len(node), False)
        return out

    def build(self, tree: dict) -> bytes:
        root = self._entries(tree, 0).ljust(ROOT_ENTRIES * 32, b"\0")
        boot = struct.pack(
            "<3s8sHBHBHHBHHHIIBBBI11s8s", b"\xEB\x3C\x90", b"YNOTOS  ", SECTOR,
            SECTORS_PER_CLUSTER, RESERVED_SECTORS, 2, ROOT_ENTRIES, 0, 0xF8, FAT_SECTORS,
            63, 255, PARTITION_START, PARTITION_SECTORS, 0x80, 0, 0x29, 0x594E4F54,
            b"YNOT ESP   ", b"FAT16   ")
        boot = boot.ljust(510, b"\0") + b"\x55\xAA"
        fat = struct.pack(f"<{len(self.fat)}H", *self.fat).ljust(FAT_SECTORS * SECTOR, b"\0")
        volume = boot.ljust(RESERVED_SECTORS * SECTOR, b"\0") + fat * 2 + root + self.data
        return bytes(volume).ljust(PARTITION_SECTORS * SECTOR, b"\0")


def _gpt_header(own: int, other: int, table: int, entries: bytes) -> bytes:
    def pack(crc: int) -> bytes:
        return struct.pack("<8sIIIIQQQQ16sQIII", b"EFI PART", 0x10000, 92, crc, 0, own,
                           other, 34, IMAGE_SECTORS - 34, DISK_ID.bytes_le, table, 128, 128,
                           zlib.crc32(entries))
    return pack(zlib.crc32(pack(0))).ljust(SECTOR, b"\0")


def build_image(tree: dict) -> bytes:
    """Builds a bootable image. `tree` maps names to bytes or nested dicts."""
    entries = struct.pack("<16s16sQQQ72s", ESP_TYPE.bytes_le, PARTITION_ID.bytes_le,
                          PARTITION_START, PARTITION_START + PARTITION_SECTORS - 1, 0,
                          "Ynot OS EFI".encode("utf-16-le")).ljust(128 * 128, b"\0")
    last = IMAGE_SECTORS - 1
    # One protective MBR partition covering the disk, so that tools which do not
    # understand GPT see it as in use.
    mbr = struct.pack("<B3sB3sII", 0, b"\0\2\0", 0xEE, b"\xFF\xFF\xFF", 1, last)
    mbr = (b"\0" * 446 + mbr).ljust(510, b"\0") + b"\x55\xAA"

    image = bytearray(IMAGE_SECTORS * SECTOR)

    def put(sector: int, content: bytes) -> None:
        image[sector * SECTOR:sector * SECTOR + len(content)] = content

    put(0, mbr)
    put(1, _gpt_header(1, last, 2, entries))
    put(2, entries)
    put(PARTITION_START, _Fat16().build(tree))
    put(last - 32, entries)
    put(last, _gpt_header(last, 1, last - 32, entries))
    assert len(image) == IMAGE_SECTORS * SECTOR
    return bytes(image)


def build_archive(programs: dict[str, bytes]) -> bytes:
    """Packs programs for the kernel. Read by kernel/core/src/archive.rs."""
    header = struct.pack("<8sII", b"YNOTPROG", 1, len(programs))
    offset = len(header) + 24 * len(programs)
    entries, files = b"", b""
    for name, data in sorted(programs.items()):
        encoded = name.encode("ascii")
        if not re.fullmatch(rb"[a-z0-9-]{1,16}", encoded):
            raise ValueError(f"bad program name {name!r}")
        entries += struct.pack("<16sII", encoded, offset + len(files), len(data))
        files += data
    return header + entries + files


def build_volume(tree: dict) -> bytes:
    """Read-only volume from nested dictionaries. Read by user/fs/src/lib.rs."""
    payload = SECTOR - 4
    sectors = [b""]

    def store(content: bytes) -> tuple[int, int]:
        first = len(sectors)
        sectors.extend(content[i:i + payload] for i in range(0, len(content), payload))
        return first, len(content)

    def store_directory(entries: dict) -> tuple[int, int]:
        table = b""
        for name, content in sorted(entries.items()):
            encoded = name.encode("ascii")
            if not re.fullmatch(rb"[ -.0-~]{1,40}", encoded) or name in (".", ".."):
                raise ValueError(f"bad file name {name!r}")
            directory = isinstance(content, dict)
            place = store_directory(content) if directory else store(content)
            table += struct.pack("<40sB7xQQ", encoded, 2 if directory else 1, *place)
        return store(table)

    root = store_directory(tree)
    sectors[0] = struct.pack("<8sI4xQQQ", b"YNOTVOL", 1, len(sectors), *root)
    volume = b""
    for number, content in enumerate(sectors):
        content = content.ljust(payload, b"\0")
        checksum = zlib.crc32(content + struct.pack("<Q", number))
        volume += content + struct.pack("<I", checksum)
    return volume
