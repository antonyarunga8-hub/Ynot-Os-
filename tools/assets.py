#!/usr/bin/env python3
"""Keeps the archive of screenshots and checks every image and document link.

    python tools/assets.py archive   make the JPEG copies and the list (Windows)
    python tools/assets.py check     check images, links and the list

Screenshots are made by `tools/ynot.py snapshot` and kept in docs/SNAPSHOTS as
PNG files. The archive has JPEG copies of them, and never anything else.
"""

import hashlib
import json
import re
import struct
import subprocess
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import brand

ROOT = Path(__file__).resolve().parent.parent
SNAPSHOTS = ROOT / "docs" / "SNAPSHOTS"
ARCHIVE = ROOT / "assets" / "system-snapshots"
START, END = "<!-- list: made by tools/assets.py -->", "<!-- end of list -->"

# The JPEG file, the folder of its original, and what it shows.
CAPTURES = [
    ("boot/ynot-os-first-boot-x86_64", "M01_BOOT", "The first boot: kernel entry and self-tests"),
    ("memory/ynot-os-memory-verification", "M02_KERNEL",
     "Self-tests of the frame allocator, page tables and heap, and the timer"),
    ("scheduler/ynot-os-scheduler-self-test", "M03_THREADS", "Self-test of threads and the scheduler"),
    ("processes/ynot-os-isolated-programs", "M03_PROCESSES",
     "Two isolated programs exchange messages"),
    ("processes/ynot-os-loaded-program", "M04_PROGRAMS", "A program loaded from the system volume"),
    ("drivers/ynot-os-device-discovery", "M04_DEVICES", "ACPI tables and PCI devices"),
    ("drivers/ynot-os-keyboard-and-disk", "M04_DRIVERS", "The keyboard and disk drivers start"),
    ("filesystem/ynot-os-file-service", "M04_FILES", "Files read from the system volume"),
    ("console/ynot-os-console-session", "M04_CONSOLE", "A session at the text console"),
    ("networking/ynot-os-network-and-ping", "M04_NETWORK", "An address from DHCP, and ping"),
    ("graphics/ynot-os-first-picture", "M05_DISPLAY", "A program draws the Mandelbrot set"),
    ("graphics/ynot-os-mouse-and-paint", "M05_MOUSE", "Painting with the mouse"),
    ("graphics/ynot-os-windows", "M05_WINDOWS", "Three programs in windows"),
    ("graphics/ynot-os-desktop", "M05_DESKTOP", "The desktop, and programs that were started with the mouse"),
    ("kernel/ynot-os-crash-report", "M05_CRASH_REPORT",
     "The crash report after a deliberate read of address zero in the kernel"),
    ("security/ynot-os-isolation-test", "M05_ISOLATION_TEST",
     "The end of the test in which hostile programs attack the kernel"),
]


def jpeg_size(data: bytes) -> tuple[int, int]:
    """Checks the structure of a JPEG file, and returns its size."""
    if data[:2] != b"\xff\xd8" or data[-2:] != b"\xff\xd9":
        raise ValueError("not a whole JPEG file")
    place = 2
    while data[place] == 0xFF:
        marker, length = struct.unpack_from(">BH", data, place + 1)
        if marker in (0xC0, 0xC1, 0xC2):
            height, width = struct.unpack_from(">HH", data, place + 5)
            return width, height
        place += 2 + length
    raise ValueError("a JPEG file without a size")


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def describe() -> list[dict]:
    entries = []
    for name, folder, state in CAPTURES:
        original = SNAPSHOTS / folder / "screen.png"
        details = json.loads((SNAPSHOTS / folder / "metadata.json").read_text(encoding="utf-8"))
        entries.append({
            "file": f"{name}.jpg",
            "shows": state,
            "captured": details["captured"],
            "commit": details["commit"],
            "build": {"kernel_sha256": details["kernel_sha256"],
                      "configuration": details["configuration"]},
            "architecture": "x86-64",
            "environment": details["emulator"],
            "hardware": "emulated",
            "verification": "captured from the running system by tools/ynot.py snapshot",
            "original": original.relative_to(ROOT).as_posix(),
            "original_sha256": digest(original),
        })
    return entries


def table(entries: list[dict]) -> str:
    lines = ["| Image | Shows | Captured | Commit | Original |", "|---|---|---|---|---|"]
    for entry in entries:
        commit = entry["commit"]
        short = f"`{commit[:7]}`" if re.match(r"[0-9a-f]{40}", commit) else "Before the first commit"
        folder = entry["original"].rsplit("/", 1)[0]
        lines.append(f"| [{entry['file']}]({entry['file']}) | {entry['shows']} "
                     f"| {entry['captured'][:10]} | {short} | [PNG and details](../../{folder}/) |")
    return "\n".join(lines)


def list_in_readme(entries: list[dict]) -> str:
    text = (ARCHIVE / "README.md").read_text(encoding="utf-8")
    before, _, rest = text.partition(START)
    _, _, after = rest.partition(END)
    return f"{before}{START}\n{table(entries)}\n{END}{after}"


def convert(source: Path, target: Path) -> None:
    target.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
                    str(ROOT / "tools" / "jpeg.ps1"), str(source), str(target)], check=True)


def archive() -> None:
    entries = describe()
    for entry in entries:
        convert(ROOT / entry["original"], ARCHIVE / entry["file"])
    for entry in entries:
        entry["sha256"] = digest(ARCHIVE / entry["file"])
    (ARCHIVE / "manifest.json").write_text(json.dumps(entries, indent=2) + "\n", encoding="utf-8",
                                           newline="\n")
    (ARCHIVE / "README.md").write_text(list_in_readme(entries), encoding="utf-8", newline="\n")
    for name in ("presentation/ynot-os-identity", "social/ynot-os-social-preview",
                 "logo/ynot-os-logo"):
        convert(brand.FOLDER / f"{name}.png", brand.FOLDER / f"{name}.jpg")
    print(f"archived {len(entries)} captures")


def check_archive(problems: list[str]) -> None:
    listed = json.loads((ARCHIVE / "manifest.json").read_text(encoding="utf-8"))
    for entry, expected in zip(listed, describe(), strict=True):
        copy = ARCHIVE / entry["file"]
        if entry != {**expected, "sha256": digest(copy)}:
            problems.append(f"{entry['file']} does not match its original or the list")
        if jpeg_size(copy.read_bytes()) != brand.png_size((ROOT / entry["original"]).read_bytes()):
            problems.append(f"{entry['file']} has another size than its original")
    files = {path.relative_to(ARCHIVE).as_posix() for path in ARCHIVE.rglob("*.*")}
    for extra in files - {entry["file"] for entry in listed} - {"README.md", "manifest.json"}:
        problems.append(f"{extra} is not in the list, so nobody knows where it comes from")
    if (ARCHIVE / "README.md").read_text(encoding="utf-8") != list_in_readme(listed):
        problems.append("the list in assets/system-snapshots/README.md is old")


def heading_anchors(text: str) -> set[str]:
    """As GitHub makes them."""
    anchors = set()
    for heading in re.findall(r"^#+ (.+)$", text, re.M):
        plain = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", heading).lower()
        anchors.add(re.sub(r"[^\w\- ]", "", plain).replace(" ", "-"))
    return anchors


def check_links(problems: list[str]) -> int:
    count = 0
    for document in [*ROOT.glob("*.md"), *(ROOT / "docs").rglob("*.md"),
                     *(ROOT / "assets").rglob("*.md")]:
        text = re.sub(r"```.*?```", "", document.read_text(encoding="utf-8"), flags=re.S)
        links = re.findall(r"\]\(([^)\s]+)\)", text)
        links += re.findall(r'(?:src|srcset|href)="([^"]+)"', text)
        for link in links:
            if re.match(r"[a-z]+:", link):
                continue
            count += 1
            path, _, anchor = link.partition("#")
            target = (document.parent / path) if path else document
            name = document.relative_to(ROOT).as_posix()
            if not target.exists():
                problems.append(f"{name} links to {link}, which does not exist")
            elif anchor and target.suffix == ".md" and \
                    anchor not in heading_anchors(target.read_text(encoding="utf-8")):
                problems.append(f"{name} links to {link}, which has no such heading")
    return count


def check() -> None:
    brand.check()
    problems: list[str] = []
    check_archive(problems)
    links = check_links(problems)
    known: dict[str, Path] = {}
    images = [path for folder in (ROOT / "assets", SNAPSHOTS) for path in folder.rglob("*")
              if path.suffix in (".png", ".jpg", ".svg", ".ico")]
    for path in images:
        data = path.read_bytes()
        try:
            if path.suffix == ".png":
                brand.png_size(data)
            elif path.suffix == ".jpg":
                jpeg_size(data)
        except (ValueError, struct.error, IndexError) as error:
            problems.append(f"{path.relative_to(ROOT)}: {error}")
        other = known.setdefault(hashlib.sha256(data).hexdigest(), path)
        if other != path:
            problems.append(f"{path.relative_to(ROOT)} is the same as {other.relative_to(ROOT)}")
    if problems:
        raise SystemExit("\n".join(f"error: {problem}" for problem in problems))
    print(f"{len(images)} images and {links} links are good")


if __name__ == "__main__":
    if sys.argv[1:] == ["archive"]:
        archive()
    elif sys.argv[1:] == ["check"]:
        check()
    else:
        raise SystemExit(__doc__)
