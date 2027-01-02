#!/usr/bin/env python3
"""Ynot OS developer tool. Run `python tools/ynot.py --help`.

Standard library only, and it never touches this computer's own disks or boot
configuration: everything it writes is under build/ and target/.
"""

import argparse
import dataclasses
import hashlib
import json
import math
import os
import platform
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from collections.abc import Callable
from datetime import datetime, timezone
from pathlib import Path

import assets
import brand
from image import build_archive, build_image, build_volume
from peer import Peer

ROOT = Path(__file__).resolve().parent.parent
BUILD = ROOT / "build"
KERNEL_TARGET = "x86_64-unknown-none"
LOADER_TARGET = "x86_64-unknown-uefi"
# Needed before the system volume can be read, so in the boot image.
BOOT_PROGRAMS = ["init", "files"]
VOLUME_PROGRAMS = ["console", "desktop", "display", "echo", "mandelbrot", "network", "paint",
                   "primes"]
TEST_PROGRAMS = ["isolation", "attack", "hardware", "storage", "reader", "stopping", "netcheck",
                 "sharing", "drawing", "pointing",
                 "windows"]
READY = "boot: boot sequence complete"
EXIT_SUCCESS, EXIT_FAILURE = 33, 35  # see kernel/arch/x86_64/src/qemu.rs


class ToolError(Exception):
    pass


class MonitorClosed(ToolError):
    pass


# --- Locating tools ---------------------------------------------------------

def find_program(name: str, *folders: Path) -> str:
    found = shutil.which(name)
    for folder in folders:
        found = found or shutil.which(name, path=str(folder))
    if not found:
        raise ToolError(f"{name} not found; see docs/BUILD_GUIDE.md")
    return found


def cargo() -> str:
    return find_program("cargo", Path.home() / ".cargo" / "bin")


def qemu() -> str:
    return find_program("qemu-system-x86_64", Path(r"C:\Program Files\qemu"))


def require_qemu(major: int) -> None:
    version = output_of(qemu(), "--version") or ""
    found = re.search(r"version (\d+)", version)
    if not found or int(found[1]) < major:
        raise ToolError(f"QEMU {major}.0 or later is needed; found: {version or 'unknown'}")


def firmware() -> Path:
    """UEFI firmware code.

    No variable store is attached, so firmware settings live in memory and every
    boot starts from the same state.
    """
    candidates = [
        Path(qemu()).resolve().parent / "share" / "edk2-x86_64-code.fd",
        Path("/usr/share/OVMF/OVMF_CODE_4M.fd"),
        Path("/usr/share/OVMF/OVMF_CODE.fd"),
        Path("/usr/share/qemu/edk2-x86_64-code.fd"),
    ]
    for code in candidates:
        if code.exists():
            return code
    raise ToolError("UEFI firmware (edk2/OVMF) not found; see docs/BUILD_GUIDE.md")


def run_cargo(*args: str, target_dir: Path | None = None) -> None:
    env = os.environ.copy()
    # Either variable would silently replace the flags in .cargo/config.toml.
    env.pop("RUSTFLAGS", None)
    env.pop("CARGO_ENCODED_RUSTFLAGS", None)
    if target_dir:
        env["CARGO_TARGET_DIR"] = str(target_dir)
    print("$ cargo", *args, flush=True)
    if subprocess.run([cargo(), *args], cwd=ROOT, env=env).returncode:
        raise ToolError(f"cargo {args[0]} failed")


# --- Building ---------------------------------------------------------------

@dataclasses.dataclass(frozen=True)
class Binaries:
    loader: bytes
    kernel: bytes
    programs: dict[str, bytes]

    def archive(self) -> bytes:
        return build_archive({name: self.programs[name] for name in BOOT_PROGRAMS})

    def hardware_archive(self) -> bytes:
        return build_archive({"init": self.programs["hardware"]})

    def storage_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["storage"],
            "files": self.programs["files"],
        })

    def stopping_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["stopping"],
            "attack": self.programs["attack"],
            "echo": self.programs["echo"],
        })

    def sharing_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["sharing"],
            "attack": self.programs["attack"],
        })

    def drawing_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["drawing"],
            "display": self.programs["display"],
        })

    def windows_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["windows"],
            "display": self.programs["display"],
        })

    def pointing_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["pointing"],
            "display": self.programs["display"],
        })

    def network_archive(self) -> bytes:
        return build_archive({
            "init": self.programs["netcheck"],
            "network": self.programs["network"],
        })

    def test_archive(self) -> bytes:
        """`init` is replaced by a program that attacks the kernel."""
        return build_archive({
            "init": self.programs["isolation"],
            "attack": self.programs["attack"],
            "echo": self.programs["echo"],
        })


def build_kernel(target_dir: Path, faults: bool = False) -> bytes:
    features = ["--features", "fault-injection"] if faults else []
    run_cargo("build", "--locked", "--release", "-p", "ynot-kernel", "--target", KERNEL_TARGET,
              *features, target_dir=target_dir)
    return (target_dir / KERNEL_TARGET / "release" / "ynot-kernel").read_bytes()


def build(target_dir: Path) -> Binaries:
    run_cargo("build", "--locked", "--release", "-p", "ynot-loader", "--target", LOADER_TARGET,
              target_dir=target_dir)
    kernel = build_kernel(target_dir)
    run_cargo("build", "--locked", "--release", "-p", "ynot-programs", "--target", KERNEL_TARGET,
              target_dir=target_dir)
    folder = target_dir / KERNEL_TARGET / "release"
    return Binaries(
        (target_dir / LOADER_TARGET / "release" / "ynot-loader.efi").read_bytes(), kernel,
        {name: (folder / name).read_bytes() for name in [*BOOT_PROGRAMS, *VOLUME_PROGRAMS, *TEST_PROGRAMS]})


def make_image(loader: bytes, kernel: bytes, archive: bytes, cmdline: str) -> bytes:
    return build_image({
        "EFI": {"BOOT": {"BOOTX64.EFI": loader}},
        "YNOT": {"KERNEL.ELF": kernel, "PROGRAMS.BIN": archive, "CMDLINE.TXT": cmdline.encode()},
    })


def system_volume(binaries: Binaries, without: str = "", **changes: bytes) -> bytes:
    """What the running system reads: the files under system/, and programs.

    For tests, `without` leaves out a file and `changes` replaces programs.
    """
    def pack(folder: Path) -> dict:
        return {path.name: pack(path) if path.is_dir() else path.read_bytes()
                for path in folder.iterdir() if path.name != without}
    programs = {name: binaries.programs[name] for name in VOLUME_PROGRAMS}
    return build_volume({**pack(ROOT / "system"), "programs": {**programs, **changes}})


def write_system_volume(binaries: Binaries) -> Path:
    path = BUILD / "ynot-system.vol"
    path.write_bytes(system_volume(binaries))
    return path


def disk_options(path: Path) -> list[str]:
    """QEMU options that attach a file as a disk Ynot OS has a driver for."""
    return ["-drive", f"if=none,id=extra,format=raw,snapshot=on,file={quote(path)}",
            "-device", "virtio-blk-pci,drive=extra"]


# QEMU's own small network: it assigns 10.0.2.15, and answers at 10.0.2.2.
NETWORK_CARD = ("-netdev", "user,id=net", "-device", "virtio-net-pci,netdev=net")


def release_image() -> tuple[Path, Binaries]:
    binaries = build(ROOT / "target")
    BUILD.mkdir(exist_ok=True)
    path = BUILD / "ynot-os-x86_64.img"
    path.write_bytes(make_image(binaries.loader, binaries.kernel, binaries.archive(), ""))
    return path, binaries


# --- Running ----------------------------------------------------------------

def qemu_command(image: Path, cpu: str, memory: str, machine: str = "q35") -> list[str]:
    return [
        qemu(), "-machine", machine,
        # The default translation cache is 1 GiB, far more than this needs.
        "-accel", "tcg,tb-size=64", "-cpu", cpu, "-m", memory, "-net", "none", "-no-reboot",
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file={quote(firmware())}",
        "-drive", f"format=raw,snapshot=on,file={quote(image)}",
        "-device", "isa-debug-exit,iobase=0xf4,iosize=0x04",
    ]


def quote(path: Path) -> str:
    return str(path).replace(",", ",,")


def boot(image: bytes, cpu: str, memory: str, machine: str = "q35", until: str | None = None,
         timeout: float = 240, devices: tuple[str, ...] = (),
         disk: bytes | None = None, steps: tuple[tuple[str | re.Pattern | Callable, str | Callable], ...] = (),
         capture: Path | None = None, with_peer: bool = False) -> tuple[int | None, str]:
    """Boots an image headless. Returns (exit status, serial output).

    `disk` is attached as a virtio disk. Each of the `steps` is a text to wait
    for, or a pattern, and what to do then: type a text (see `press_keys`),
    use the mouse (see `mouse`), or
    one of the actions below. The text must appear on the screen or, if it starts with
    "serial:", on the serial port after the last such text. A function gets the
    width, height and pixels of the screen instead, and says whether they fit. What the screen
    showed is added to the output.

    STOP ends the test, NMI makes the kernel report a fatal exception, and
    FREEZE limits the disk to one byte a second.
    `with_peer` connects a network card to a `Peer`, whose notes are added too.
    `capture` is where to save a picture of the screen at STOP.

    With `until`, stops as soon as that text appears; the status is then None.
    A timeout also gives None.
    """
    with tempfile.TemporaryDirectory(prefix="ynot-") as folder:
        work = Path(folder)
        (work / "disk.img").write_bytes(image)
        serial = work / "serial.log"
        command = qemu_command(work / "disk.img", cpu, memory, machine)
        command += ["-display", "none", "-serial", f"file:{serial}", *devices]
        if disk is not None:
            (work / "extra.img").write_bytes(disk)
            command += disk_options(work / "extra.img")
        peer = Peer() if with_peer else None
        if peer:
            command += peer.options()
        monitor, position, seen, screen = None, 0, "", ""
        if steps:
            port = free_port()
            command += ["-qmp", f"tcp:127.0.0.1:{port},server=on,wait=off"]
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL)
        deadline = time.monotonic() + timeout
        try:
            while process.poll() is None and time.monotonic() < deadline:
                if until and until in read_serial(serial):
                    break
                if steps:
                    wanted, action = steps[0]
                    monitor = monitor or Monitor(port, process)
                    if isinstance(wanted, str) and wanted.startswith("serial:"):
                        wanted = wanted.removeprefix("serial:")
                        found = read_serial(serial).find(wanted, position)
                        position = max(position, found + len(wanted) if found >= 0 else 0)
                    elif callable(wanted):
                        found = 0 if wanted(*read_pixels(monitor, work / "screen.ppm")) else -1
                    else:
                        text = read_screen(monitor, work / "screen.ppm")
                        found = text.find(wanted) if isinstance(wanted, str) else (
                            0 if wanted.search(text) else -1)
                        screen = f"--- screen ---\n{text}\n"
                        seen += screen if found >= 0 else ""
                    if found >= 0:
                        steps = steps[1:]
                        if action == STOP:
                            if capture:
                                monitor.execute("screendump", filename=str(capture), format="png")
                            break
                        if action == NMI:
                            monitor.execute("inject-nmi")
                        elif action == FREEZE:
                            limits = dict.fromkeys(
                                ("bps_rd", "bps_wr", "iops", "iops_rd", "iops_wr"), 0)
                            monitor.execute("block_set_io_throttle", device="extra", bps=1,
                                            **limits)
                        elif callable(action):
                            action(monitor)
                        else:
                            press_keys(monitor, action)
                        continue
                time.sleep(0.1)
            status = process.poll()
        except MonitorClosed:
            # The system can switch the machine off at any moment.
            status = process.wait(30)
        finally:
            if monitor:
                monitor.connection.close()
            process.kill()
            process.wait()
            seen += peer.stop() if peer else ""
        if steps:
            seen += f"{UNFINISHED}: {steps[0][0]!r}. Last screen: ---\n{screen}"
        return status, read_serial(serial) + seen


def free_port() -> int:
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


STOP, NMI, FREEZE = "<stop>", "<nmi>", "<freeze>"
UNFINISHED = "--- never seen"
# All of it, because a slow computer shows the first line long before the last.
CRASH_REPORT = re.compile(r"\n\[error\] cpu: FATAL EXCEPTION 2[\s\S]*system halted")
KEY_NAMES = {" ": "spc", "\n": "ret", "\b": "backspace", "/": "slash", ".": "dot",
             "-": "minus", "!": "shift-1", "\x03": "ctrl-c", "\x0E": "alt-tab"}


def press_keys(monitor: "Monitor", text: str) -> None:
    """Presses the keys of a US keyboard that give this text."""
    for character in text:
        combination = KEY_NAMES.get(character, character)
        if character.isupper():
            combination = "shift-" + character.lower()
        monitor.execute("send-key", keys=[{"type": "qcode", "data": key}
                                          for key in combination.split("-")])
        time.sleep(0.2)  # QEMU holds each key for a tenth of a second


def mouse(*actions: tuple[int, int] | str, then: str = "") -> Callable:
    """Moves the mouse, to the right and down, or changes a button: "left"
    presses it, and "-left" releases it. Then types a text."""
    def perform(monitor: "Monitor") -> None:
        def send(*events: tuple[str, dict]) -> None:
            monitor.execute("input-send-event", events=[
                {"type": kind, "data": data} for kind, data in events])

        def move(x: int, y: int) -> None:
            send(("rel", {"axis": "x", "value": x}), ("rel", {"axis": "y", "value": y}))
        for action in actions:
            if isinstance(action, str):
                send(("btn", {"button": action.removeprefix("-"),
                              "down": not action.startswith("-")}))
                time.sleep(0.05)
                continue
            # A mouse cannot say more than 255 at once.
            steps = max(1, -(-max(map(abs, action)) // 100))
            for step in range(steps):
                move(*(part * (step + 1) // steps - part * step // steps for part in action))
                time.sleep(0.02)
        # QEMU sends what it still holds back only when something happens.
        for _ in range(3):
            time.sleep(0.05)
            move(0, 0)
        press_keys(monitor, then)
    return perform


def read_pixels(monitor: "Monitor", picture: Path) -> tuple[int, int, bytes]:
    """The width and height of the emulated display, and three bytes a pixel."""
    monitor.execute("screendump", filename=str(picture))
    kind, size, _, pixels = picture.read_bytes().split(b"\n", 3)
    assert kind == b"P6", "not a picture"
    width, height = map(int, size.split())
    return width, height, pixels


def shows(*parts: tuple[int, int, int, int, int]) -> Callable:
    """Checks that rectangles have one color each, given as left, top, right,
    bottom and color. The screen must have the usual size."""
    def check(width: int, height: int, pixels: bytes) -> bool:
        return (width, height) == (1280, 800) and all(
            pixels[3 * (y * width + left):3 * (y * width + right)]
            == color.to_bytes(3, "big") * (right - left)
            for left, top, right, bottom, color in parts for y in range(top, bottom))
    check.__qualname__ = f"shows{parts}"
    return check


def shows_pointer(x: int, y: int, *parts: tuple[int, int, int, int, int]) -> Callable:
    """Checks for the pointer at a place, and as `shows`."""
    return shows((x, y, x + 1, y + 1, 0), (x, y + 8, x + 1, y + 9, 0),
                 (x + 1, y + 3, x + 3, y + 4, 0xFFFFFF), (x + 5, y + 11, x + 6, y + 12, 0xFFFFFF),
                 (x + 8, y + 17, x + 9, y + 18, 0xFFFFFF), *parts)


def shows_mandelbrot(width: int, height: int, pixels: bytes) -> bool:
    """Calculates some pixels again, with the steps that mandelbrot.rs uses."""
    def color(x: int, y: int) -> bytes:
        real, imaginary = (x - 440) * (2**24 // 200), (y - 200) * (2**24 // 200)
        a = b = rounds = 0
        while rounds < 96 and (a * a >> 24) + (b * b >> 24) <= 4 << 24:
            a, b = (a * a >> 24) - (b * b >> 24) + real, (2 * a * b >> 24) + imaginary
            rounds += 1
        if rounds == 96:
            return bytes(3)
        return bytes(min(start + rounds * slope, 255) for start, slope in ((8, 5), (16, 9), (48, 14)))

    left, top = window_at(width, height, (640, 400), 1)
    at = lambda x, y: pixels[3 * ((top + y) * width + left + x):][:3]
    # The last row first, because it is drawn last.
    return all(at(x, y) == color(x, y) for y in (399, *range(0, 399, 7)) for x in range(0, 640, 9))


def window_at(width: int, height: int, size: tuple[int, int], others: int = 0) -> tuple[int, int]:
    """Where the display service first puts the picture of a window, as in
    user/display/src/windows.rs."""
    return tuple(min((screen - (part + frame)) // 2 + others % 8 * 28, screen - (part + frame))
                 + before for screen, part, frame, before
                 in zip((width, height), size, (4, 30), (2, 28)))


FRONT, BACK = 0x2B6CC4, 0x3A4252


def read_text(width: int, pixels: bytes, corner: tuple[int, int], columns: int, rows: int,
              scale: int) -> str:
    """Reads text from its pixels. Knows the layout and the font of text/src."""
    font = {}
    source = (ROOT / "text/src/font.rs").read_text(encoding="utf-8")
    for code, row in enumerate(re.findall(r"^    \[((?:0x[0-9A-F]{2}(?:, )?){7})\]", source, re.M)):
        font[tuple(int(bits, 16) for bits in row.split(", "))] = chr(0x20 + code)
    lines = []
    for row in range(rows):
        line = ""
        for column in range(columns):
            left, top = corner[0] + column * 6 * scale, corner[1] + row * 10 * scale
            pixel = lambda x, y: pixels[3 * ((top + scale * y) * width + left + scale * x)]
            glyph = tuple(sum((pixel(x, y) > 128) << (4 - x) for x in range(5)) for y in range(7))
            line += font.get(glyph, "\N{REPLACEMENT CHARACTER}")
        lines.append(line.rstrip())
    return "\n".join(lines).rstrip()


def read_screen(monitor: "Monitor", picture: Path) -> str:
    """The text in the console's window, if it is where it opens, or else on the
    whole screen. Nothing before the kernel has drawn anything."""
    width, height, pixels = read_pixels(monitor, picture)
    scale = 2 if width >= 1000 else 1
    size = (80 * 6 * scale + 16, 30 * 10 * scale + 16)
    left, top = window_at(width, height, size)
    corner = pixels[3 * ((top - 27) * width + left):][:3]
    if corner in (FRONT.to_bytes(3, "big"), BACK.to_bytes(3, "big")):
        return read_text(width, pixels, (left + 8, top + 8), 80, 30, scale)
    return read_text(width, pixels, (8, 8), (width - 16) // (6 * scale),
                     (height - 16) // (10 * scale), scale)


def title_is(left: int, top: int, title: str) -> Callable:
    """Checks the title of a window whose frame has its corner there."""
    def check(width: int, height: int, pixels: bytes) -> bool:
        # A letter more, to see that nothing follows.
        return read_text(width, pixels, (left + 10, top + 7), len(title) + 1, 1, 2) == title
    check.__qualname__ = f"title_is({left}, {top}, {title!r})"
    return check


def shows_wallpaper(width: int, height: int, pixels: bytes) -> bool:
    """Compares what is around the console and right of the tiles with the
    original in tools/brand.py, but not the pixels at an edge."""
    scale = 8 * height / 1440
    parts = brand.place(brand.symbol(brand.NIGHT, "#2A1E1A"), width / 2 - 118 * scale,
                        -140 * height / 1440, scale)

    def is_inside(x: float, y: float, outline: brand.Contour) -> bool:
        sides = zip(outline, outline[1:] + outline[:1])
        return sum((b > y) != (d > y) and x < a + (c - a) * (y - b) / (d - b)
                   for (a, b), (c, d) in sides) % 2 == 1

    def color(x: float, y: float) -> str:
        for name, outlines in parts:
            if any(is_inside(x, y, outline) for outline in outlines):
                return name
        return brand.INK
    seen = set()
    for y in (*range(1, 77, 5), *range(724, height - 1, 5)):
        for x in range(153, width - 1, 11):
            around = {color(x + a, y + b) for a in (-0.5, 1.5) for b in (-0.5, 1.5)}
            if len(around) == 1:
                seen |= around
                if pixels[3 * (y * width + x):][:3] != bytes.fromhex(around.pop()[1:]):
                    return False
    # The middle of the symbol is behind the console.
    return seen == {brand.INK, brand.NIGHT}


def both(*checks: Callable) -> Callable:
    def check(*screen) -> bool:
        return all(part(*screen) for part in checks)
    check.__qualname__ = " and ".join(part.__qualname__ for part in checks)
    return check


def disk_pattern(sectors: int) -> bytes:
    """Checked by user/programs/src/bin/hardware.rs."""
    return b"".join((i * 0x9E37_79B9_7F4A_7C15 % 2**64).to_bytes(8, "little")
                    for i in range(sectors * 64))


def storage_volume(binaries: Binaries) -> bytes:
    """Checked by user/programs/src/bin/storage.rs. One sector is damaged."""
    def pattern(length: int) -> bytes:
        return bytes((i * 31 + length) % 256 for i in range(length))
    sizes = [0, 1, 507, 508, 509, 1016, 1017, 1500, 100_000]
    volume = bytearray(build_volume({
        "damaged": b"D" * 508 + b"to be damaged",
        "programs": {name: binaries.programs[name] for name in ("echo", "reader")},
        "sizes": {str(length): pattern(length) for length in sizes},
        "text": {"a": {"b": {"hello.txt": b"hello"}}},
    }))
    volume[volume.index(b"to be damaged")] ^= 1
    return bytes(volume)


def read_serial(path: Path) -> str:
    if not path.exists():
        return ""
    text = path.read_bytes().decode("utf-8", "replace").replace("\r", "")
    # Firmware mixes terminal control sequences into its own output.
    return re.sub(r"\x1b\[[0-9;=?]*[A-Za-z]", "", text)


# --- Boot tests -------------------------------------------------------------

PAGE_FAULT = "FATAL EXCEPTION 14 (page fault)"
# Fault name -> text that must all appear in the diagnostic output.
FAULTS = {
    "panic": ["KERNEL PANIC at kernel", "requested by the command line"],
    "divide": ["FATAL EXCEPTION 0 (divide error)"],
    "invalid-opcode": ["FATAL EXCEPTION 6 (invalid opcode)"],
    "null-read": [PAGE_FAULT, "read at 0x0: page not mapped"],
    "identity-read": [PAGE_FAULT, "read at 0x", "page not mapped"],
    "write-rodata": [PAGE_FAULT, "write at 0xffffffff8", "protection violation"],
    "write-text": [PAGE_FAULT, "write at 0xffffffff8", "protection violation"],
    "execute-stack": [PAGE_FAULT, "instruction fetch at 0xffffffff8", "protection violation"],
    "execute-direct-map": [PAGE_FAULT, "instruction fetch at 0xffff8", "protection violation"],
    "execute-heap": [PAGE_FAULT, "instruction fetch at 0xffffd", "protection violation"],
    "write-kernel-alias": [PAGE_FAULT, "write at 0xffff8", "page not mapped"],
    "write-after-protect": [PAGE_FAULT, "write at 0xffffe", "protection violation"],
    "read-after-unmap": [PAGE_FAULT, "read at 0xffffe", "page not mapped"],
    "heap-double-free": ["KERNEL PANIC", "kernel heap: DoubleFree"],
    "heap-corruption": ["KERNEL PANIC", "kernel heap: Corrupted"],
    "thread-stack-overflow": ["FATAL EXCEPTION 8 (double fault)", "in thread 'victim'"],
    "thread-panic": ["KERNEL PANIC", "in thread 'victim'"],
    "block-with-lock": ["KERNEL PANIC", "blocking while holding a lock"],
    "unexpected-interrupt": ["FATAL EXCEPTION 128 (unexpected interrupt)"],
    "stack-overflow": ["FATAL EXCEPTION 8 (double fault)"],
}
# With or without a system volume.
BOOTED = [
    "exception handling self-test passed",
    "lower half unmapped",
    "frame self-test passed",
    "page-table self-test passed",
    "heap self-test passed",
    "from the loader",
    "interrupt self-test passed",
    "scheduler self-test passed",
    " tables, 0 rejected",
    "1 I/O APIC(s)",
    "keyboard: ready",
    "init finished",
    READY,
]

HEALTHY = BOOTED + [
    "[user ] init: volume: about/, 1 entries",
    "[user ] init: volume: programs/, 8 entries",
    "mouse: ready",
    "[user ] display: ready, 1280 x 800",
    "[user ] desktop: ready, 2 programs",
    "[user ] init: volume: welcome.txt, 83 bytes",
    "[user ] init: Welcome to Ynot OS.",
    "[user ] init: echo service answered 3 messages",
    "[user ] console: ready",
]
RED, GREEN, BLUE, BACKGROUND = 0xFF0000, 0x00FF00, 0x0000FF, 0x0B101A
GRAY = 0x404040
# What user/programs/src/bin/drawing.rs draws, step by step. It waits for a key
# each time, and says in the log when something looks the same as before.
DRAWING_SESSION = (
    (re.compile(r"look: text$"), "x"),
    # Text can only be above it, and keeps away from the edge.
    (shows((0, 400, 1280, 800, RED), (0, 0, 8, 400, BACKGROUND)), "x"),
    ("serial:look: still red half", ""),
    (shows((0, 400, 1280, 800, RED)), "x"),
    (re.compile(r"written while covered\n.*look: text again$", re.S), "x"),
    (re.compile(r"look: text, without pictures$"), "x"),
    (shows((0, 0, 1280, 335, BACKGROUND), (0, 335, 538, 465, BACKGROUND),
           (538, 335, 540, 465, BACK), (540, 363, 740, 383, RED), (540, 383, 616, 463, RED),
           (616, 471, 720, 473, FRONT), (618, 411, 718, 471, GREEN), (720, 383, 740, 463, RED),
           (742, 335, 1280, 465, BACKGROUND), (0, 473, 1280, 800, BACKGROUND)), "x"),
    (shows((540, 363, 690, 383, BLUE), (690, 363, 740, 383, RED), (618, 411, 718, 471, GREEN),
           (540, 383, 616, 463, BLUE), (720, 383, 740, 463, RED)), "x"),
    (shows((540, 363, 740, 463, BLUE), (0, 0, 1280, 335, BACKGROUND)), "x"),
    (re.compile(r"look: text after pictures$"), "x"),
)
# What user/programs/src/bin/pointing.rs asks for.
MANY = ("left", (20, -12), "-left", (20, -12)) * 10
POINTING_SESSION = (
    ("serial:pointing: move", mouse((30, -20))),
    ("serial:pointing: click", mouse("left", "right", "-left", "-right", "middle", "-middle")),
    ("serial:pointing: do much", mouse(*MANY, "right", then="x")),
    ("serial:pointing: let go", mouse("-right")),
    ("serial:pointing: move without pictures", mouse((-3000, -3000), then="x")),
    (re.compile(r"pointing: look at the text$"), ""),
    # The pointer would be in the corner, where there is never any text.
    (shows((0, 0, 1280, 8, BACKGROUND), (0, 0, 8, 800, BACKGROUND)), "x"),
    ("serial:pointing: to red", mouse((550, 373))),
    ("serial:pointing: look at red", ""),
    (shows_pointer(550, 373, (540, 363, 550, 463, RED), (562, 363, 616, 463, RED),
                   (618, 411, 718, 471, GREEN)), "x"),
    ("serial:pointing: to green", mouse((78, 48))),
    ("serial:pointing: drag", mouse("left", (-200, 0))),
    ("serial:pointing: look at the drag", ""),
    (shows_pointer(428, 421, (442, 363, 538, 463, BACKGROUND), (540, 363, 616, 463, RED),
                   (618, 411, 718, 471, GREEN)), "x"),
    ("serial:pointing: drop", mouse("-left")),
    ("serial:pointing: back to red", mouse((122, 0))),
    ("serial:pointing: press", mouse("left")),
    ("serial:pointing: carry to green", mouse((78, 0), "-left")),
    ("serial:pointing: do much on green",
     mouse(*("left", (4, 3), "-left", (-4, -3)) * 20, (40, 30), "right", then="x")),
    ("serial:pointing: stop", mouse("-right")),
)
# What user/programs/src/bin/windows.rs asks for. Red is at 540, 363 and green at
# 568, 391, until it is moved. The mouse starts in the middle of the screen.
WINDOW_SESSION = (
    ("serial:windows: look at all of it", ""),
    (both(shows((2, 28, 1278, 798, BLUE), (0, 28, 2, 800, FRONT), (0, 798, 1280, 800, FRONT)),
          title_is(0, 0, "large")), "x"),
    ("serial:windows: look at both", ""),
    (both(shows((568, 391, 768, 491, GREEN), (540, 363, 566, 463, RED), (538, 335, 540, 465, BACK),
                (566, 363, 568, 493, FRONT)),
          title_is(538, 335, "red"), title_is(566, 363, "green one")), "ab"),
    ("serial:windows: switch", "\x0E"),
    ("serial:windows: look at red", ""),
    (both(shows((540, 363, 740, 463, RED), (742, 391, 768, 491, GREEN),
                (538, 335, 540, 465, FRONT), (768, 391, 770, 493, BACK)),
          title_is(538, 335, "red")), "c"),
    ("serial:windows: click on green", mouse((120, 70), "left", "-left")),
    # From the title to a place beyond the corner of the screen.
    ("serial:windows: move green", mouse((-100, -90), "left", (3000, 3000), "-left", then="d")),
    ("serial:windows: look at the corner", ""),
    (both(shows((1078, 698, 1278, 798, GREEN), (1076, 698, 1078, 800, FRONT),
                (540, 363, 740, 463, RED), (742, 335, 1000, 660, BACKGROUND)),
          title_is(1076, 670, "green one")), "e"),
    ("serial:windows: type", "f"),
    ("serial:windows: look behind them", ""),
    (both(shows((0, 0, 1280, 10, RED), (0, 10, 1280, 335, GRAY), (0, 335, 538, 800, GRAY),
                (540, 363, 740, 463, RED), (742, 335, 1280, 670, GRAY),
                (1078, 698, 1278, 798, GREEN)), title_is(538, 335, "red")), "h"),
    ("serial:windows: click on the background", mouse((-1179, -699), "left", "-left")),
    ("serial:windows: type again", "i"),
    # The cross of red is at 728, 349.
    ("serial:windows: nearly close red", mouse((628, 249), "left", (0, 200), "-left")),
    ("serial:windows: close red", mouse((0, -200), "left", "-left")),
    ("serial:windows: look at the rest", ""),
    (both(shows((400, 300, 700, 500, GRAY), (1078, 698, 1278, 798, GREEN)),
          title_is(1076, 670, "green one")), "g"),
    ("serial:windows: look at the background", ""),
    (shows_pointer(728, 349, (0, 0, 1280, 10, RED), (0, 10, 1280, 349, GRAY),
                   (0, 380, 1280, 800, GRAY)), mouse((3000, -3000), "left", "-left")),
)
# What paint.rs shows, if it is the second window. The mouse starts in the middle.
INK, CHERRY, BLUE_PAINT, PAPER = 0x1B1F2A, 0xD63A2F, 0x2B6CC4, 0xF7F5EE
# The tiles of user/programs/src/bin/desktop.rs: mandelbrot is at 12, 12 and paint
# at 12, 120. Each is 128 wide and 96 high.
IDLE, HOVERED, PRESSED, SIGN = 0x1C2738, 0x2B3A55, 0x2B6CC4, 0x2F73D9


def shows_tiles(first: int, second: int) -> Callable:
    """Checks the colors of both, which are above their names."""
    return shows(*((12, top, 140, top + 10, color) for top, color in ((12, first), (120, second))),
                 *((54, top + 13, 98, top + 16, SIGN) for top in (12, 120)))


DESKTOP_SESSION = (
    (both(shows_wallpaper, shows_tiles(IDLE, IDLE), title_is(150, 77, "console")),
     mouse((-610, -200))),
    (both(shows_tiles(IDLE, HOVERED), shows_pointer(30, 200)), mouse("left")),
    # Let go beside it, which starts nothing. Then clicked.
    (shows_tiles(IDLE, PRESSED), mouse((0, 60), "-left", (0, -60), "left", "-left")),
    (shows((348, 281, 988, 641, PAPER), (348, 241, 454, 281, INK)), ""),
    # It started only once.
    ("for the commands.\nstarted paint, 'stop paint' ends it\n> _", "\x0Epro"),
    # What is being typed stays.
    ("\n> pro_", mouse((0, -110), "left", "-left")),
    (re.compile(r"\nstarted mandelbrot, 'stop mandelbrot' ends it\n(mandelbrot: done\n)?> pro_"),
     "\x0Egrams\n"),
    ("> programs\n  paint\n  mandelbrot\n> _", "stop paint\n"),
    ("\npaint was stopped\n> _", "stop mandelbrot\n"),
    ("\nmandelbrot was stopped\n> _", "clear\nrun echo\n"),
    # While another program has the console.
    ("\nrunning echo, Ctrl+C stops it\n_", mouse((0, 110), "left", "-left")),
    ("\nrunning echo, Ctrl+C stops it\nstarted paint, 'stop paint' ends it\n_", "\x0E\x03"),
    ("echo was stopped\n> _", "exit\n"),
)
ISOLATED = [
    "'attack' caused exception 14 (page fault)",
    "read at 0xffffffff80000000: protection violation",
    "write at 0xffffffff80000000: protection violation",
    "instruction fetch at 0xffffffff80000000: protection violation",
    "'attack' caused exception 13 (general protection fault)",
    # Control characters are replaced, so a program cannot forge a line.
    "[user ] attack: line?[info ] boot: forged ?[2J",
    "isolation test passed (28 attacks)",
    "init finished",
    READY,
]
# A person at the keyboard. Each text must be on the screen before the next line
# is typed, so none can be on it earlier. It must also stay there until someone
# looks, however long that takes.
CONSOLE_SESSION = (
    ("serial:console: ready", "help\n"),
    ("exit               end the console\nCtrl+C             stop the program", "list\n"),
    ("\n  welcome.txt                     83 bytes\n> _", "list /programs/\n"),
    ("\n  primes ", "show about\n"),
    ("that is a directory, so use 'list'", "list welcome.txt\n"),
    ("that is a file, so use 'show'", "show welcome.txt/x\n"),
    ("part of that path is not a directory", "show about/version.txt\n"),
    ("> show about/version.txt\n0.1.0\n> _", "shox\bw nothing\n"),
    ("> show nothing\nthere is nothing with that name\n> _", "Dance\n"),
    ("'Dance' is not a command. Type 'help'.", "network\n"),
    ("> network\nthere is no network\n> _", "ping 10.0.2.2\n"),
    ("> ping 10.0.2.2\nthere is no network\n> _", "ping 10.0.2\n"),
    ("use it like this: ping ADDRESS", "show\n"),
    ("use it like this: show FILE", "abandoned\x03"),
    ("> abandoned^C\n> _", "clear\n"),
    # Two programs, one that waits and one that never does.
    ("> _", "run echo\n"),
    ("running echo, Ctrl+C stops it\n_", "hi there\n"),
    ("\nhi there\nhi there\n_", "half"),
    ("\nhalf_", "\x03"),
    ("\nhalf^C\necho was stopped\n> _", "run primes\n"),
    # Any of its lines, because the first ones soon scroll away.
    (re.compile(r"\n\d+000 primes up to \d+\n"), "\x03"),
    ("\nprimes was stopped\n> _", "run welcome\n"),
    ("> run welcome\nthere is nothing with that name", "clear\n"),
    # Hostile programs: a crash, a flood, and text that would erase the screen.
    ("> _", "run attack\n"),
    ("running attack", "0write-kernel\n"),
    ("attack crashed (processor exception 14)\n> _", "run attack\n"),
    ("exception 14)\n> run attack\nrunning attack, Ctrl+C stops it\n_", "0draw\n"),
    ("\n???drawn?[2J\nattack ended\n> _", "run attack\n"),
    ("attack ended\n> run attack\nrunning attack, Ctrl+C stops it\n_", "0send-forever\n"),
    ("\nmore\nmore\nmore\nmore\n", "\x03"),
    # It never stops by itself, and must not outlive the console.
    ("attack was stopped\n> _", "draw attack\n"),
    ("\nstarted attack, 'stop attack' ends it\n> _", "exit\n"),
)
FORBIDDEN = [UNFINISHED, "NOT STOPPED", "ISOLATION FAILED", "HARDWARE FAILED", "STORAGE FAILED", "STOPPING FAILED",
             "SHARING FAILED", "DRAWING FAILED", "POINTING FAILED", "WINDOWS FAILED", "NETWORK FAILED", "PEER FAILED", "network: not available", "[peer ] a ",
             "keyboard: not available",
             "the desktop does not end", "the desktop ended", "the desktop could not", "there is no list of programs",
             "disk: not available", "disk: stopped", "interrupts are not available",
             "\n[info ] boot: forged"]


def boot_tests(repeat: int, only: str = "", clean: Binaries | None = None) -> None:
    """`clean` is what building in an empty directory gives, if known."""
    require_qemu(9)  # the first version that emulates x2APIC
    binaries = build(ROOT / "target")
    loader, kernel = binaries.loader, binaries.kernel
    if clean and clean != binaries:
        # Cargo compares timestamps, so restoring an old file can fool it.
        raise ToolError("target/ holds a stale build: delete it and run again")
    # A separate directory, so that a fault-injection kernel can never be
    # mistaken for, or packaged as, the release one.
    faulty = build_kernel(ROOT / "target" / "fault-injection", faults=True)
    if b"requested by the command line" in kernel:
        raise ToolError("fault injection is present in the release kernel")

    volume = system_volume(binaries)
    leave = (("serial:console: ready", "exit\n"),)
    cases = []

    def case(name, kernel_bytes, cmdline, status, expected, cpu="qemu64", memory="256M",
             machine="q35", until=None, archive=None, devices=(),
             disk=volume, steps=None, with_peer=False):
        if steps is None:
            # The console waits for a person, wherever it is started.
            steps = leave if disk is volume and not archive and not until else ()
        archive = binaries.archive() if archive is None else archive
        cases.append((name, kernel_bytes, archive, cmdline, cpu, memory, machine, status, expected,
                      until, devices, disk, steps, with_peer))

    for i in range(repeat):
        case(f"boot {i + 1}/{repeat}", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY)
    case("boot, all CPU features", kernel, "exit=qemu", EXIT_SUCCESS,
         HEALTHY + ["smep on, smap on, umip on", "x2APIC timer"], cpu="max")
    case("boot, memory-mapped APIC", kernel, "exit=qemu", EXIT_SUCCESS,
         HEALTHY + ["xAPIC timer"], cpu="qemu64,-x2apic")
    case("boot without a disk", kernel, "exit=qemu", EXIT_SUCCESS,
         BOOTED + ["[user ] init: no system volume: Unreadable"], disk=None)
    case("release kernel ignores fault requests", kernel, "exit=qemu fault=panic", EXIT_SUCCESS,
         HEALTHY + ["ignoring fault=panic"])
    case("every free frame overwritten", faulty, "exit=qemu stress=memory", EXIT_SUCCESS,
         HEALTHY + ["stress test passed"])
    case("hundreds of short-lived threads", faulty, "exit=qemu stress=threads", EXIT_SUCCESS,
         HEALTHY + ["stress test passed (400 threads)"])
    case("programs started again and again", faulty, "exit=qemu stress=processes", EXIT_SUCCESS,
         HEALTHY + ["stress test passed (20 runs)"], steps=leave * 22)
    # The release kernel, with hostile programs. With and without the processor
    # features that separate the kernel's memory further.
    for cpu in ("qemu64", "max"):
        case(f"hostile programs, {cpu} processor", kernel, "exit=qemu", EXIT_SUCCESS,
             ISOLATED, cpu=cpu, archive=binaries.test_archive())
    for name, archive, reason in [
        ("damaged archive", b"YNOTPROG" + b"\xff" * 64, "program archive rejected: BadVersion"),
        ("missing init", build_archive({}), "init could not start: NotFound"),
        ("damaged init", build_archive({"init": b"not a program"}),
         "init could not start: BadProgram"),
        # A valid ELF file, but for the kernel's part of the address space.
        ("init in kernel memory", build_archive({"init": kernel}),
         "init could not start: BadProgram"),
        ("init that fails", build_archive({"init": binaries.programs["init"]}),
         "init failed: Exited(3)"),
    ]:
        case(f"kernel reports {name}", kernel, "exit=qemu", EXIT_FAILURE,
             ["KERNEL PANIC", reason, "system halted"], archive=archive)
    case("older chipset", kernel, "exit=qemu", EXIT_SUCCESS,
         HEALTHY + ["8086:1237 host bridge", "8086:7010 IDE storage"], machine="pc")
    case("devices behind a bridge, two processors", kernel, "exit=qemu", EXIT_SUCCESS,
         BOOTED + ["2 processor(s)", "8086:29c0 host bridge", "8086:2922 SATA storage",
                    "1b36:000c PCI bridge", "[info ] pci: 01:00.0 1af4:1041 network",
                    "1af4:1042 storage", "disk: virtio, 1024 KiB",
                    "network: virtio, address 52:54:00:12:34:56",
                    "[user ] init: no system volume: NotAVolume"],
         disk=None,
         devices=("-smp", "2", "-device", "pcie-root-port,id=bridge1,bus=pcie.0",
                  "-device", "virtio-net-pci,bus=bridge1",
                  "-drive", "if=none,id=extra,format=raw,file.driver=null-co,file.size=1M",
                  "-device", "virtio-blk-pci,drive=extra,disable-legacy=on,bus=pcie.0"))
    case("boot with a disk that fails", kernel, "exit=qemu", EXIT_SUCCESS,
         BOOTED + ["disk: virtio, 1024 KiB", "[user ] init: no system volume: Unreadable"],
         disk=None,
         devices=("-drive", "if=none,id=extra,format=raw,file.driver=blkdebug,"
                  "file.image.driver=null-co,file.image.size=1M,"
                  "file.inject-error.0.event=read_aio",
                  "-device", "virtio-blk-pci,drive=extra"))
    # Frozen only once the kernel runs, because firmware reads the disk too.
    case("boot with a disk that stops answering", kernel, "exit=qemu", EXIT_SUCCESS,
         BOOTED + ["disk: stopped", "disk: stopped: it did not finish a request",
                   "[user ] init: no system volume: Unreadable"],
         steps=(("serial:exception handling self-test passed", FREEZE),))
    case("using the console while the disk stops answering", kernel, "exit=qemu", EXIT_SUCCESS,
         HEALTHY + ["disk: stopped", "disk: stopped: it did not finish a request"],
         steps=(("serial:console: ready", FREEZE), ("> _", "show about/version.txt\n"),
                ("the disk cannot be read\n> _", "exit\n")))
    case("boot with a damaged volume", kernel, "exit=qemu", EXIT_SUCCESS,
         BOOTED + ["[user ] init: no system volume: Damaged"],
         disk=volume[:20] + b"\xff" + volume[21:])
    echo = bytearray(volume)
    echo[volume.index(binaries.programs["echo"][5080:5588])] ^= 1
    for name, disk, reason in [
        ("damaged program", bytes(echo), "File(Damaged)"),
        ("invalid program", system_volume(binaries, echo=b"not a program"), "Kernel(BadProgram)"),
        ("huge program", system_volume(binaries, echo=bytes(300_000)), "TooLarge"),
    ]:
        case(f"boot with a volume holding a {name}", kernel, "exit=qemu", EXIT_SUCCESS,
             BOOTED + [f"[user ] init: echo could not be loaded: {reason}"], disk=disk,
             steps=leave)
    for cpu in ("qemu64", "max"):
        case(f"file service with good and bad clients, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["[user ] init: storage test passed", "init finished", READY], cpu=cpu,
             archive=binaries.storage_archive(), disk=storage_volume(binaries))
    stopped = ["[user ] init: stopping test passed", "init finished", READY]
    for cpu in ("qemu64", "max"):
        case(f"stopping programs, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS, stopped, cpu=cpu,
             archive=binaries.stopping_archive())
    shared = ["[user ] init: sharing test passed", "'attack' caused exception 14 (page fault)",
              "init finished", READY]
    for cpu in ("qemu64", "max"):
        case(f"sharing memory, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS, shared, cpu=cpu,
             archive=binaries.sharing_archive())
    case("sharing memory, little of it", kernel, "exit=qemu", EXIT_SUCCESS, shared,
         memory="128M", archive=binaries.sharing_archive())
    case("sharing memory without losing any", faulty, "exit=qemu stress=processes", EXIT_SUCCESS,
         shared + ["stress test passed (20 runs)"], archive=binaries.sharing_archive())
    case("stopping programs without losing memory", faulty, "exit=qemu stress=processes",
         EXIT_SUCCESS, stopped + ["stress test passed (20 runs)"],
         archive=binaries.stopping_archive())
    # Interrupts reach the keyboard and the disk differently in each mode.
    for cpu in ("max", "qemu64,-x2apic"):
        case(f"typing and disk reads, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["keyboard: ready", "disk: virtio, 1024 KiB, read-only",
              "[user ] init: read 2048 sectors correctly", "[user ] init: typed 'Ynot OS-1!'",
              "init finished", READY],
             cpu=cpu, archive=binaries.hardware_archive(), disk=disk_pattern(2048),
             steps=(("serial:waiting for a typed line", "Ynot OS-1!\n"),))
    # The attack program takes a line as a number and the name of an attack.
    testing = system_volume(binaries, attack=binaries.programs["attack"])
    for cpu in ("qemu64", "max"):
        case(f"using the console, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["init finished", READY], cpu=cpu, disk=testing, steps=CONSOLE_SESSION)
    case("the log returns to the screen after the console", kernel, "", None,
         ["--- screen ---", "init finished"], steps=(*leave, ("processor idle", STOP)))
    case("a crash report replaces the console", kernel, "", None,
         ["FATAL EXCEPTION 2", "system halted"],
         steps=(("serial:console: ready", "run primes\n"),
                (re.compile(r"\d+ primes up to \d+"), NMI),
                (CRASH_REPORT, STOP)))
    for cpu in ("qemu64", "max"):
        case(f"drawing, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["[user ] init: drawing test passed", "[user ] display: ready, 1280 x 800",
              "init finished", READY], cpu=cpu, archive=binaries.drawing_archive(),
             steps=DRAWING_SESSION)
    case("a program that draws at the console", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY,
         # What is typed into its window does not reach the console.
         steps=(("serial:console: ready", "draw mandelbrot\n"), (shows_mandelbrot, "exit\n\x0E"),
                ("\nstarted mandelbrot, 'stop mandelbrot' ends it\nmandelbrot: done\n> _",
                 "programs\n"),
                ("> programs\n  mandelbrot\n> _", "stop mandelbrot\n"),
                ("\nmandelbrot was stopped\n> _", "run mandelbrot\n"),
                ("so use 'draw mandelbrot'\nmandelbrot ended\n> _", "draw\n"),
                ("use it like this: draw PROGRAM\n> _", "draw nothing\n"),
                ("there is nothing with that name\n> _", "programs\n"),
                ("> programs\nnone\n> _", "stop paint\n"),
                ("paint is not running\n> _", "draw primes\n"),
                # Its lines come above the one that is being typed.
                (re.compile(r"\nprimes: \d+ primes up to \d+\n"), "stop primes"),
                (re.compile(r"\nprimes: \d+ primes up to \d+\n> stop primes_$"), "\n"),
                ("\nprimes was stopped\n> _", "draw echo\n"),
                # Ends with the console.
                (re.compile(r"started echo, 'stop echo' ends it\n(echo:\n)?> _$"), "exit\n")))
    for cpu in ("qemu64", "max"):
        case(f"windows, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["[user ] init: window test passed", "init finished", READY],
             cpu=cpu, archive=binaries.windows_archive(), steps=WINDOW_SESSION)
    for cpu in ("qemu64,-x2apic", "max"):
        case(f"pointing, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["mouse: ready", "[user ] init: pointing test passed", "init finished", READY],
             cpu=cpu, archive=binaries.pointing_archive(), steps=POINTING_SESSION)
    case("painting with the mouse", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY,
         steps=(("serial:console: ready", "draw paint\n"),
                (shows((348, 281, 988, 641, PAPER), (348, 241, 454, 281, INK),
                       (454, 241, 560, 273, CHERRY), (454, 273, 988, 281, INK)),
                 mouse((28, 41), "left", (100, 0), "-left", (0, 50))),
                (shows_pointer(768, 491, (666, 439, 771, 444, INK), (666, 444, 768, 481, PAPER)),
                 # Picks another color, paints out of the picture, and wipes.
                 mouse((-260, -230), "left", "-left", (0, 280), "left", (-400, 0), "-left",
                       (580, -100), "right", (30, 0), "-right", (0, 150))),
                (shows_pointer(718, 591, (348, 539, 511, 544, CHERRY), (454, 273, 988, 281, CHERRY),
                               (666, 439, 679, 444, INK), (679, 439, 728, 444, PAPER),
                               (728, 439, 771, 444, INK)), "\x0E"),
                # Closed with its cross, which is behind the console now.
                ("\nstarted paint, 'stop paint' ends it\n> _", "\x0E"),
                # The pointer then leaves the console, whose text it would cover.
                (title_is(346, 213, "paint"), mouse((258, -364), "left", "-left", (220, 0))),
                ("\npaint ended\n> _", "run paint\n"),
                ("so use 'draw paint'\npaint ended\n> _", "exit\n")))
    for cpu in ("qemu64", "max"):
        case(f"the desktop, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY, cpu=cpu,
             steps=DESKTOP_SESSION)
    # The console works without it. Then there is one color behind the windows.
    for name, disk, reason in [
        ("a desktop", system_volume(binaries, desktop=b"not a program"),
         ["the desktop could not", "be loaded: Kernel(BadProgram)"]),
        ("a list of programs", system_volume(binaries, without="desktop.txt"),
         ["there is no list of programs", "programs: NotFound"]),
        # Echo sends messages that are not names.
        ("a desktop that keeps to the rules",
         system_volume(binaries, desktop=binaries.programs["echo"]), []),
        # Keeps the processor busy, and does not end with the session.
        ("a desktop that ever ends", system_volume(binaries, desktop=binaries.programs["attack"]),
         ["the desktop does not end", "the desktop ended", "ended: Stopped"]),
    ]:
        case(f"console without {name}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["[user ] console: ready", "init finished", READY, *reason], disk=disk,
             steps=(("for the commands.\n> _", "draw paint\n"),
                    (shows((0, 0, 150, 800, BACKGROUND), (348, 281, 988, 641, PAPER)), "\x0E"),
                    ("\nstarted paint, 'stop paint' ends it\n> _", "exit\n")))
    case("a crash report replaces a picture", kernel, "", None,
         ["FATAL EXCEPTION 2", "system halted"],
         steps=(("serial:console: ready", "draw mandelbrot\n"), (shows_mandelbrot, NMI),
                (CRASH_REPORT, STOP)))
    case("console without a keyboard or a mouse", kernel, "", None,
         ["keyboard: not available", "mouse: not available", "[user ] display: there is no keyboard",
          "console: ready"], machine="q35,i8042=off",
         steps=(("Type 'help' for the commands.\n> _", STOP),))
    case("console on a small screen", kernel, "exit=qemu", EXIT_SUCCESS,
         ["framebuffer 800x600", "init finished", READY],
         devices=("-vga", "none", "-device", "VGA,xres=800,yres=600"),
         steps=(("serial:console: ready", "show welcome.txt\n"),
                ("Welcome to Ynot OS. A program outside the kernel", "draw mandelbrot\n"),
                (shows_mandelbrot, "\x0Estop mandelbrot\n"),
                ("mandelbrot was stopped\n> _", "exit\n")))
    case("console without a display service", kernel, "exit=qemu", EXIT_SUCCESS,
         ["the display service could not be loaded", "init finished", READY],
         disk=system_volume(binaries, display=b"not a program"),
         steps=(("serial:console: ready", "draw mandelbrot\n"),
                ("there is no display\n> _", "run primes\n"),
                (re.compile(r"\d+ primes up to \d+"), "\x03"),
                ("primes was stopped\n> _", "exit\n")))
    case("console without a screen", kernel, "exit=qemu", EXIT_SUCCESS,
         ["no framebuffer", "[user ] display: there is no screen",
          "there is no screen or no keyboard", "init finished", READY],
         devices=("-vga", "none"), steps=())
    for cpu in ("max", "qemu64,-x2apic"):
        case(f"network service with a hostile peer, {cpu}", kernel, "exit=qemu", EXIT_SUCCESS,
             ["[user ] init: network test passed", "[peer ] the guest got its address",
              "[peer ] the guest answered ARP", "[peer ] the guest answered a ping",
              "[peer ] the flood is over", "[peer ] the attack is over", "init finished", READY],
             cpu=cpu, archive=binaries.network_archive(), with_peer=True)
    # The other side is QEMU's, so both agree on the protocols.
    case("using the network at the console", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY,
         devices=NETWORK_CARD,
         steps=(("serial:network: address 10.0.2.15/24", ""),
                # Either can be first.
                ("for the commands.\n> _", "network\n"),
                ("address    10.0.2.15/24\ngateway    10.0.2.2\nhardware   52:54:00:12:34:56\n> _",
                 "ping 10.0.2.2\n"),
                (re.compile(r"(10\.0\.2\.2 replied [^\n]* ms\n){3}> _"), "ping 10.0.2.77\n"),
                ("no reply\nno reply\nno reply\n> _", "ping 127.0.0.1\n"),
                ("there is no way to reach that address\n> _", "exit\n")))
    case("console on a silent network", kernel, "exit=qemu", EXIT_SUCCESS, HEALTHY,
         devices=("-netdev", "hubport,hubid=1,id=net", "-device", "virtio-net-pci,netdev=net"),
         steps=(("serial:console: ready", "network\n"),
                ("address    none yet\nhardware   52:54:00:12:34:56\n> _", "ping 10.0.2.2\n"),
                ("this machine has no address yet\n> _", "exit\n")))
    # 256 MiB of the 512 MiB is placed above the 4 GiB boundary.
    case("boot, RAM above 4 GiB", kernel, "exit=qemu", EXIT_SUCCESS,
         HEALTHY + ["highest usable address 0x110000000"], memory="512M",
         machine="q35,max-ram-below-4g=256M")
    for name, expected in FAULTS.items():
        case(f"fault: {name}", faulty, f"exit=qemu fault={name}", EXIT_FAILURE,
             [*expected, "system halted"])
    refused = "BOOT FAILED: kernel image rejected"
    case("loader refuses truncated kernel", kernel[:5000], "", None, [refused], until=refused)
    case("loader refuses non-kernel file", b"not a kernel" * 100, "", None, [refused],
         until=refused)

    cases = [c for c in cases if only in c[0]]
    if not cases:
        raise ToolError(f"no boot test name contains {only!r}")

    logs = BUILD / "boot-tests"
    shutil.rmtree(logs, ignore_errors=True)
    logs.mkdir(parents=True)
    results = []
    for (name, kernel_bytes, archive, cmdline, cpu, memory, machine, wanted, expected,
         until, devices, disk, steps, with_peer) in cases:
        started = time.monotonic()
        # Images are 64 MiB each, so only one exists at a time.
        image = make_image(loader, kernel_bytes, archive, cmdline)
        status, output = boot(image, cpu, memory, machine, until, devices=devices, disk=disk,
                              steps=steps, with_peer=with_peer)
        missing = [text for text in expected if text not in output]
        bad = [text for text in FORBIDDEN if text in output and text not in expected]
        passed = status == wanted and not missing and not bad
        seconds = round(time.monotonic() - started, 1)
        log = re.sub(r"[^a-z0-9]+", "-", name.lower()).strip("-") + ".log"
        (logs / log).write_text(output, encoding="utf-8")
        results.append({"name": name, "passed": passed, "status": status, "expected": wanted,
                        "missing": missing, "cpu": cpu, "memory": memory,
                        "machine": machine, "seconds": seconds,
                        "log": log})
        print(f"{'PASS' if passed else 'FAIL'}  {name}  ({seconds}s)", flush=True)
        if not passed:
            print(f"      status {status}, expected {wanted}; missing {missing}; bad {bad}\n"
                  f"      log: build/boot-tests/{log}")
            if os.environ.get("GITHUB_ACTIONS"):
                # Annotations are public; job logs need a signed-in account.
                print(f"::error title=Boot test failed: {name}::status {status}, expected "
                      f"{wanted}; missing {missing}")

    report = {**build_identity(binaries), "only": only or None, "results": results}
    (BUILD / "boot-tests.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")
    failed = sum(not r["passed"] for r in results)
    print(f"{len(results) - failed} of {len(results)} boot tests passed")
    if failed:
        raise ToolError(f"{failed} boot test(s) failed")


# --- Evidence ---------------------------------------------------------------

def output_of(*command: str) -> str | None:
    result = subprocess.run(command, cwd=ROOT, capture_output=True, text=True)
    return result.stdout.strip() if result.returncode == 0 else None


def build_identity(binaries: Binaries) -> dict:
    commit = output_of("git", "rev-parse", "--verify", "HEAD")
    dirty = bool(output_of("git", "status", "--porcelain"))
    return {
        "captured": datetime.now(timezone.utc).isoformat(timespec="seconds"),
        "commit": f"{commit}{' plus uncommitted changes' if dirty else ''}" if commit
                  else "none (repository has no commits yet)",
        "loader_sha256": hashlib.sha256(binaries.loader).hexdigest(),
        "kernel_sha256": hashlib.sha256(binaries.kernel).hexdigest(),
        "programs_sha256": hashlib.sha256(binaries.archive()).hexdigest(),
        "volume_sha256": hashlib.sha256(system_volume(binaries)).hexdigest(),
        "configuration": "release",
        "target": "x86-64 UEFI",
        "emulator": (output_of(qemu(), "--version") or "unknown").splitlines()[0],
        "host": platform.system(),
    }


class Monitor:
    """Minimal client for the QEMU machine protocol."""

    def __init__(self, port: int, process: subprocess.Popen) -> None:
        # QEMU needs a moment before it listens. Linux refuses at once until
        # then, while Windows keeps trying for two seconds.
        deadline = time.monotonic() + 30
        while True:
            try:
                self.connection = socket.create_connection(("127.0.0.1", port), timeout=30)
                break
            except ConnectionRefusedError:
                if process.poll() is not None:
                    raise ToolError(f"QEMU ended with status {process.returncode}") from None
                if time.monotonic() > deadline:
                    raise ToolError("QEMU does not listen for commands") from None
                time.sleep(0.05)
        self.stream = self.connection.makefile("rw", encoding="utf-8")
        self.stream.readline()  # greeting
        self.execute("qmp_capabilities")

    def execute(self, name: str, **arguments) -> None:
        try:
            self.stream.write(json.dumps({"execute": name, "arguments": arguments}) + "\n")
            self.stream.flush()
        except ConnectionError:
            raise MonitorClosed("QEMU closed the monitor connection") from None
        while line := self.read_line():
            reply = json.loads(line)
            if "error" in reply:
                raise ToolError(f"QEMU {name}: {reply['error']['desc']}")
            if "return" in reply:
                return
        raise MonitorClosed("QEMU closed the monitor connection")

    def read_line(self) -> str:
        try:
            return self.stream.readline()
        except ConnectionError:
            return ""


def write_name(monitor: "Monitor") -> None:
    """Writes YNOT in paint.rs, with one color for each letter."""
    circle = [(round(365 + 45 * math.sin(math.tau * step / 24)),
               round(195 - 75 * math.cos(math.tau * step / 24))) for step in range(25)]
    letters = [
        (1, [[(80, 120), (120, 190), (120, 270)], [(160, 120), (120, 190)]]),
        (2, [[(200, 270), (200, 120), (280, 270), (280, 120)]]),
        (3, [circle]),
        (4, [[(450, 120), (550, 120)], [(500, 120), (500, 270)]]),
    ]
    actions, place = [], (320, 200)

    def go(target: tuple[int, int]) -> None:
        nonlocal place
        actions.append((target[0] - place[0], target[1] - place[1]))
        place = target
    for color, strokes in letters:
        for start, *others in [[(color * 106 + 53, 15)], *strokes]:
            go(start)
            actions.append("left")
            for target in others:
                go(target)
            actions.append("-left")
    go((540, 280))
    mouse(*actions)(monitor)


def snapshot(folder: Path, scene: str) -> None:
    """Boots the system and captures its real screen and serial log. Only the
    session shows the image that is released."""
    image, binaries = release_image()
    # Taken before the evidence itself makes the working tree look modified.
    details = {**build_identity(binaries), "cpu": "max", "memory": "256M",
               "devices": "virtio disk with the system volume, virtio network card"}
    steps = (("serial:network: address", ""), ("for the commands.\n> _", "help\n"),
             ("Ctrl+C             stop", "list\n"),
             ("83 bytes\n> _", "show welcome.txt\n"), ("Welcome to Ynot OS.", "network\n"),
             ("hardware ", "ping 10.0.2.2\n"),
             (re.compile(r"(10\.0\.2\.2 replied [^\n]*\n){3}> _"), "run primes\n"),
             (re.compile(r"\d+ primes up to \d+"), "\x03"),
             # Moves the console to the top left, with the mouse on its title.
             ("primes was stopped\n> _", mouse((0, -309), "left", (-3000, -3000), "-left")),
             (title_is(0, 0, "console"), "draw mandelbrot\n"),
             (shows_mandelbrot, mouse((500, 227), "left", (3000, -3000), "-left")),
             (title_is(636, 0, "mandelbrot"), "\x0Edraw paint\n"),
             (shows((376, 309, 1016, 669, PAPER)),
              mouse((-779, 255), "left", (3000, 3000), "-left", (-321, -201))),
             (title_is(636, 370, "paint"), write_name),
             # Where the last stroke ends, and the end of its color.
             (shows_pointer(638 + 540, 398 + 280, (1136, 518, 1141, 668, BLUE_PAINT)), STOP))
    data = image.read_bytes()
    if scene == "desktop":
        # Starts both programs with the mouse, and moves them to the right.
        steps = (("for the commands.\n> _", "programs\n"),
                 ("none\n> _", mouse((-564, -340), "left", "-left")),
                 (shows_mandelbrot, mouse((424, 167), "left", (3000, -3000), "-left")),
                 (title_is(636, 0, "mandelbrot"), mouse((-1203, 172), "left", "-left")),
                 (shows((376, 309, 1016, 669, PAPER)),
                  mouse((424, 83), "left", (3000, 3000), "-left", (-321, -201))),
                 *steps[-2:])
    elif scene == "crash":
        # A real fault, which only this kernel can be asked for.
        faulty = build_kernel(ROOT / "target" / "fault-injection", faults=True)
        details |= {"configuration": "release, with fault injection: fault=null-read",
                    "kernel_sha256": hashlib.sha256(faulty).hexdigest()}
        data = make_image(binaries.loader, faulty, binaries.archive(), "fault=null-read")
        # The fault waits until the console has ended.
        steps = (("serial:console: ready", "exit\n"), ("system halted", STOP))
    elif scene == "isolation":
        archive = binaries.test_archive()
        details |= {"configuration": "release kernel, with hostile test programs",
                    "programs_sha256": hashlib.sha256(archive).hexdigest()}
        data = make_image(binaries.loader, binaries.kernel, archive, "")
        steps = (("serial:init finished", STOP),)
    folder.mkdir(parents=True, exist_ok=True)
    picture = folder.resolve() / "screen.png"
    picture.unlink(missing_ok=True)
    _, log = boot(data, "max", "256M", disk=system_volume(binaries), steps=steps,
                  capture=picture, devices=NETWORK_CARD)
    if not picture.exists():
        raise ToolError("the scene did not finish:\n" + log)
    log, _, _ = log.partition("--- screen ---")
    (folder / "serial.log").write_text(log[log.index("ynot-loader"):], encoding="utf-8",
                                       newline="\n")
    (folder / "metadata.json").write_text(json.dumps(details, indent=2) + "\n", encoding="utf-8",
                                          newline="\n")
    print(f"captured {folder}")


# --- Checks -----------------------------------------------------------------

def check() -> None:
    run_cargo("fmt", "--all", "--check")
    strict = ["--", "-D", "warnings"]
    run_cargo("clippy", "--locked", "--all-targets", *strict)
    run_cargo("clippy", "--locked", "-p", "ynot-loader", "--target", LOADER_TARGET, *strict)
    run_cargo("clippy", "--locked", "-p", "ynot-kernel", "--target", KERNEL_TARGET, *strict)
    run_cargo("clippy", "--locked", "-p", "ynot-kernel", "--target", KERNEL_TARGET,
              "--features", "fault-injection", *strict)
    run_cargo("clippy", "--locked", "-p", "ynot-programs", "-p", "ynot-user", "--target",
              KERNEL_TARGET, *strict)
    run_cargo("test", "--locked")
    print("$ tools/assets.py check", flush=True)
    assets.check()


def reproducible() -> Binaries:
    """Builds twice from separate, empty directories and compares the images."""
    digests = []
    for attempt in ("first", "second-with-a-longer-path"):
        with tempfile.TemporaryDirectory(prefix=f"ynot-{attempt}-") as folder:
            binaries = build(Path(folder))
            # The test programs are not in the image, but must not vary either.
            image = make_image(binaries.loader, binaries.kernel, binaries.archive(), "")
            image += system_volume(binaries) + binaries.test_archive()
            image += binaries.hardware_archive() + binaries.storage_archive()
            image += binaries.stopping_archive() + binaries.network_archive()
            image += binaries.sharing_archive() + binaries.drawing_archive()
            image += binaries.pointing_archive() + binaries.windows_archive()
            digests.append(hashlib.sha256(image).hexdigest())
    if digests[0] != digests[1]:
        raise ToolError(f"builds differ: {digests[0]} and {digests[1]}")
    print(f"reproducible: image and test programs sha256 {digests[0]}")
    return binaries


def main() -> None:
    parser = argparse.ArgumentParser(description="Build, run and test Ynot OS.")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("build", help="build the bootable disk image")
    commands.add_parser("run", help="build and boot in a QEMU window (serial log on stdout)")
    commands.add_parser("check", help="formatting, lints and unit tests")
    tests = commands.add_parser("boot-test", help="boot and fault-injection tests in QEMU")
    tests.add_argument("--repeat", type=int, default=3, help="number of plain boots (default 3)")
    tests.add_argument("--only", default="", help="run only tests whose name contains this text")
    capture = commands.add_parser("snapshot", help="capture a real screenshot and serial log")
    capture.add_argument("folder", type=Path)
    capture.add_argument("--scene", choices=("session", "desktop", "crash", "isolation"), default="session",
                         help="what to show: windows and the console, the desktop, a kernel "
                              "crash report, or hostile programs (default session)")
    commands.add_parser("repro", help="verify that builds are reproducible")
    commands.add_parser("ci", help="check, repro and boot-test")
    args = parser.parse_args()

    if args.command == "build":
        path, binaries = release_image()
        print(f"built {path} and {write_system_volume(binaries)}")
    elif args.command == "run":
        path, binaries = release_image()
        subprocess.run([*qemu_command(path, "max", "512M"), "-serial", "stdio", *NETWORK_CARD,
                        *disk_options(write_system_volume(binaries))])
    elif args.command == "check":
        check()
    elif args.command == "boot-test":
        boot_tests(args.repeat, args.only)
    elif args.command == "snapshot":
        snapshot(args.folder, args.scene)
    elif args.command == "repro":
        reproducible()
    elif args.command == "ci":
        check()
        boot_tests(3, clean=reproducible())


if __name__ == "__main__":
    try:
        main()
    except Exception as error:
        if os.environ.get("GITHUB_ACTIONS"):
            # Public, unlike the job's log. A line break would end it.
            print(f"::error title={type(error).__name__}::{error}".replace("\n", " "), flush=True)
        if isinstance(error, ToolError):
            sys.exit(f"error: {error}")
        raise
