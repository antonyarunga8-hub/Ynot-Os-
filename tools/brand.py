#!/usr/bin/env python3
"""Draws the Ynot OS logo family. Needs only Python's standard library.

    python tools/brand.py          write every SVG, PNG and ICO in assets/branding
    python tools/brand.py check    compare the SVG files with the drawing, and
                                   check the images

The coordinates in this file are the source of the logo, and the SVG files are
its master copies. JPEG files are made from the PNG files by tools/jpeg.ps1.
"""

import math
import struct
import sys
import xml.etree.ElementTree as ElementTree
import zlib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FOLDER = ROOT / "assets" / "branding"

INK, WHITE = "#0B101A", "#FFFFFF"
BLUE, ORANGE = "#2F73D9", "#E0661A"
PALE_BLUE, PALE_ORANGE = "#7FB0FF", "#FF9A4D"
NIGHT = "#121A29"

Contour = list[tuple[float, float]]
Shape = tuple[str, list[Contour]]  # A color, and outlines filled by the even-odd rule.


# --- The drawing ------------------------------------------------------------

def symbol(arms: str, kernel: str, gap: float = 14, half: float = 30) -> list[Shape]:
    """The symbol, 236 x 208, from (0, 0). Every line is horizontal, vertical or
    at 45 degrees. `gap` is measured along an axis and `half` is half of the
    kernel's diagonal and half of the width of an arm's top."""
    x, y = 118, 88
    left = [(0, 0), (2 * half, 0), (x - gap / 2, x - gap / 2 - 2 * half)]
    # The inner end of an arm is parallel to the side of the kernel.
    total = x + y - half - gap
    left[2] = ((total + 2 * half) / 2, (total - 2 * half) / 2)
    left.append((total / 2, total / 2))
    right = [(2 * x - a, b) for a, b in left]
    stem = half * 0.7
    notch = y + half + gap
    return [
        (arms, [left, right, [(x - stem, notch - stem), (x, notch), (x + stem, notch - stem),
                              (x + stem, 208), (x - stem, 208)]]),
        (kernel, [[(x, y - half), (x + half, y), (x, y + half), (x - half, y)]]),
    ]


def small_symbol(arms: str, kernel: str) -> list[Shape]:
    """For 32 pixels and less, with gaps that are still visible."""
    return symbol(arms, kernel, gap=26, half=34)


def circle(x: float, y: float, radius: float) -> Contour:
    return [(x + radius * math.cos(math.tau * step / 96), y + radius * math.sin(math.tau * step / 96))
            for step in range(96)]


def letter_s() -> Contour:
    """A line of even width along two half ellipses."""
    def along(x: float, y: float, start: float, end: float) -> Contour:
        angles = [math.radians(start + (end - start) * step / 32) for step in range(33)]
        return [(x + 16 * math.cos(angle), y + 14 * math.sin(angle)) for angle in angles]
    line = along(23, 21, -28, -270) + along(23, 49, -90, 152)[1:]
    sides: tuple[Contour, Contour] = ([], [])
    for index, (x, y) in enumerate(line):
        (a, b), (c, d) = line[max(index - 1, 0)], line[min(index + 1, len(line) - 1)]
        length = math.hypot(c - a, d - b)
        across, down = 7 * (b - d) / length, 7 * (c - a) / length
        sides[0].append((x + across, y + down))
        sides[1].append((x - across, y - down))
    return sides[0] + sides[1][::-1]


LETTERS: dict[str, tuple[float, list[Contour]]] = {  # Width and outlines, 70 high.
    "Y": (60, [[(0, 0), (16.5, 0), (30, 25), (43.5, 0), (60, 0), (37, 42), (37, 70), (23, 70), (23, 42)]]),
    "N": (55, [[(0, 70), (0, 0), (14, 0), (41, 45), (41, 0), (55, 0), (55, 70), (41, 70), (14, 25),
                (14, 70)]]),
    "O": (72, [circle(36, 35, 36), circle(36, 35, 22)]),
    "T": (52, [[(0, 0), (52, 0), (52, 14), (33, 14), (33, 70), (19, 70), (19, 14), (0, 14)]]),
    "S": (46, [letter_s()]),
    " ": (18, []),
}


def text_width(text: str) -> float:
    return sum(LETTERS[letter][0] + 12 for letter in text) - 12


def wordmark(text: str, color: str) -> list[Shape]:
    """Letters of our own, so no font is needed. 70 high, from (0, 0)."""
    contours, x = [], 0.0
    for letter in text:
        width, outlines = LETTERS[letter]
        contours += [[(a + x, b) for a, b in outline] for outline in outlines]
        x += width + 12
    return [(color, contours)]


def place(shapes: list[Shape], x: float, y: float, scale: float = 1) -> list[Shape]:
    return [(color, [[(a * scale + x, b * scale + y) for a, b in contour] for contour in contours])
            for color, contours in shapes]


def rectangle(color: str, width: float, height: float, radius: float = 0, x: float = 0,
              y: float = 0) -> Shape:
    if not radius:
        return color, [[(x, y), (x + width, y), (x + width, y + height), (x, y + height)]]
    outline = []
    for corner, (a, b) in enumerate([(x + width - radius, y + height - radius),
                                     (x + radius, y + height - radius), (x + radius, y + radius),
                                     (x + width - radius, y + radius)]):
        outline += [(a + radius * math.cos(math.radians(90 * corner + 90 * step / 24)),
                     b + radius * math.sin(math.radians(90 * corner + 90 * step / 24)))
                    for step in range(25)]
    return color, [outline]


class Drawing:
    def __init__(self, title: str, width: float, height: float, shapes: list[Shape]):
        self.title, self.width, self.height, self.shapes = title, width, height, shapes

    def svg(self) -> str:
        def number(value: float) -> str:
            return f"{value:.2f}".rstrip("0").rstrip(".").replace("-0", "0") if abs(value) < 0.005 \
                else f"{value:.2f}".rstrip("0").rstrip(".")
        lines = [f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {number(self.width)} '
                 f'{number(self.height)}" width="{number(self.width)}" '
                 f'height="{number(self.height)}" role="img">', f"  <title>{self.title}</title>"]
        for color, contours in self.shapes:
            data = "".join("M" + "L".join(f"{number(x)} {number(y)}" for x, y in contour) + "Z"
                           for contour in contours)
            lines.append(f'  <path fill="{color}" fill-rule="evenodd" d="{data}"/>')
        return "\n".join(lines) + "\n</svg>\n"

    def png(self, width: int) -> bytes:
        """Each row is the average of eight lines, with exact coverage along them."""
        lines = 8
        scale = width / self.width
        height = round(self.height * scale)
        rows = [None] * height
        for color, contours in self.shapes:
            rgb = tuple(bytes.fromhex(color[1:]))
            edges = []
            for contour in contours:
                points = [(x * scale, y * scale * lines) for x, y in contour]
                for (a, b), (c, d) in zip(points, points[1:] + points[:1]):
                    if b != d:
                        edges.append((a, b, c, d) if b < d else (c, d, a, b))
            crossings: dict[int, list[float]] = {}
            for a, b, c, d in edges:
                for line in range(max(math.ceil(b - 0.5), 0),
                                  min(math.ceil(d - 0.5), height * lines)):
                    x = a + (c - a) * (line + 0.5 - b) / (d - b)
                    crossings.setdefault(line, []).append(min(max(x, 0), width))
            covered: dict[int, tuple[list[float], list[tuple[int, int]]]] = {}
            for line, places in crossings.items():
                places.sort()
                part, whole = covered.setdefault(line // lines, ([0.0] * (width + 1), []))
                for start, end in zip(places[::2], places[1::2]):
                    first, last = int(start), int(end)
                    if first == last:
                        part[first] += end - start
                        continue
                    part[first] += first + 1 - start
                    part[last] += end - last
                    whole.append((first + 1, last))
            for y, (part, whole) in covered.items():
                change = [0] * (width + 2)
                for first, last in whole:
                    change[first] += 1
                    change[last] -= 1
                row = rows[y] = rows[y] or bytearray(4 * width)
                count, x = 0, 0
                stops = [x for x in range(width) if change[x] or part[x]] + [width]
                for index, x in enumerate(stops[:-1]):
                    count += change[x]
                    self._blend(row, x, x + 1, rgb, (count + part[x]) / lines)
                    self._blend(row, x + 1, stops[index + 1], rgb, count / lines)
        blank = bytes(4 * width)
        return encode_png(width, height, [bytes(row) if row else blank for row in rows])

    @staticmethod
    def _blend(row: bytearray, start: int, end: int, rgb: tuple[int, ...], cover: float) -> None:
        if end <= start or cover <= 0:
            return
        if cover >= 0.999:
            row[4 * start:4 * end] = bytes((*rgb, 255)) * (end - start)
            return
        for x in range(start, end):
            red, green, blue, alpha = row[4 * x:4 * x + 4]
            below = alpha / 255 * (1 - cover)
            total = cover + below
            mixed = (round((new * cover + old * below) / total)
                     for new, old in zip(rgb, (red, green, blue)))
            row[4 * x:4 * x + 4] = bytes((*mixed, round(255 * total)))


# --- Image files ------------------------------------------------------------

def encode_png(width: int, height: int, rows: list[bytes]) -> bytes:
    """RGBA rows. Leaves out the transparency if there is none."""
    channels = 4
    if all(row[3::4].count(255) == width for row in rows):
        channels = 3
        solid = []
        for row in rows:
            less = bytearray(3 * width)
            less[0::3], less[1::3], less[2::3] = row[0::4], row[1::4], row[2::4]
            solid.append(bytes(less))
        rows = solid

    def chunk(kind: bytes, data: bytes) -> bytes:
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    header = struct.pack(">IIBBBBB", width, height, 8, 6 if channels == 4 else 2, 0, 0, 0)
    data = zlib.compress(b"".join(b"\0" + row for row in rows), 9)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", data)
            + chunk(b"IEND", b""))


def png_size(data: bytes) -> tuple[int, int]:
    """Checks the structure of a PNG file, and returns its size."""
    if data[:8] != b"\x89PNG\r\n\x1a\n":
        raise ValueError("not a PNG file")
    place, kind = 8, b""
    while kind != b"IEND":
        length, kind = struct.unpack_from(">I4s", data, place)
        body = data[place + 8:place + 8 + length]
        if struct.unpack_from(">I", data, place + 8 + length)[0] != zlib.crc32(kind + body):
            raise ValueError("a damaged PNG file")
        place += 12 + length
    return struct.unpack_from(">II", data, 16)


def encode_ico(images: list[tuple[int, bytes]]) -> bytes:
    offset = 6 + 16 * len(images)
    directory, body = struct.pack("<HHH", 0, 1, len(images)), b""
    for size, data in images:
        directory += struct.pack("<BBBBHHII", size % 256, size % 256, 0, 0, 1, 32, len(data),
                                 offset + len(body))
        body += data
    return directory + body


# --- The family -------------------------------------------------------------

def full(arms: str, kernel: str, letters: str, title: str = "Ynot OS") -> Drawing:
    """The symbol, and the name on two lines of the same height together."""
    scale = 90 / 70
    shapes = place(symbol(arms, kernel), 24, 24)
    shapes += place(wordmark("YNOT", letters), 300, 24, scale)
    shapes += place(wordmark("OS", letters), 300, 24 + 208 - 90, scale)
    return Drawing(title, 300 + text_width("YNOT") * scale + 24, 256, shapes)


def horizontal(arms: str, kernel: str, letters: str) -> Drawing:
    shapes = place(symbol(arms, kernel), 24, 24)
    shapes += place(wordmark("YNOT OS", letters), 306, 24 + 104 - 52.5, 1.5)
    return Drawing("Ynot OS", 306 + text_width("YNOT OS") * 1.5 + 24, 256, shapes)


def vertical(arms: str, kernel: str, letters: str) -> Drawing:
    width = text_width("YNOT OS") + 48
    shapes = place(symbol(arms, kernel), (width - 236) / 2, 24)
    shapes += place(wordmark("YNOT OS", letters), 24, 272)
    return Drawing("Ynot OS", width, 272 + 70 + 24, shapes)


def alone(arms: str, kernel: str, make=symbol) -> Drawing:
    return Drawing("Ynot OS symbol", 256, 256, place(make(arms, kernel), 10, 24))


def icon(make=symbol) -> Drawing:
    scale = 0.64 if make is symbol else 0.8
    shapes = [rectangle(INK, 256, 256, 56)]
    shapes += place(make(WHITE, ORANGE), 128 - 118 * scale, 128 - 104 * scale, scale)
    return Drawing("Ynot OS icon", 256, 256, shapes)


def splash() -> Drawing:
    shapes = [rectangle(INK, 1920, 1080)]
    shapes += place(symbol(WHITE, ORANGE), 960 - 118 * 1.2, 360, 1.2)
    shapes += place(wordmark("YNOT OS", WHITE), 960 - text_width("YNOT OS") / 2 * 0.8, 680, 0.8)
    return Drawing("Ynot OS boot splash", 1920, 1080, shapes)


def wallpaper() -> Drawing:
    """The symbol, larger than the screen and hardly lighter than it, so that
    windows stay easy to read."""
    shapes = [rectangle(INK, 2560, 1440)]
    shapes += place(symbol(NIGHT, "#2A1E1A"), 1000, -140, 8)
    return Drawing("Ynot OS wallpaper", 2560, 1440, shapes)


def social() -> Drawing:
    logo = horizontal(WHITE, ORANGE, WHITE)
    scale = 1000 / logo.width
    shapes = [rectangle(INK, 1280, 640)]
    shapes += place(logo.shapes, 140, 320 - 128 * scale, scale)
    return Drawing("Ynot OS", 1280, 640, shapes)


def presentation() -> Drawing:
    """One sheet with the family on light and dark, and the colors."""
    shapes = [rectangle(WHITE, 1920, 1280), rectangle(INK, 960, 480, x=960),
              rectangle("#F2F4F8", 960, 480, y=480), rectangle(BLUE, 960, 480, x=960, y=480)]

    def centred(drawing: Drawing, x: float, y: float, scale: float) -> None:
        shapes.extend(place(drawing.shapes, x - drawing.width * scale / 2,
                            y - drawing.height * scale / 2, scale))
    centred(full(BLUE, ORANGE, BLUE), 480, 240, 1)
    centred(full(WHITE, ORANGE, WHITE), 1440, 240, 1)
    centred(vertical(INK, ORANGE, INK), 300, 720, 0.8)
    centred(icon(), 700, 720, 1)
    centred(horizontal(WHITE, WHITE, WHITE), 1440, 720, 0.75)
    for index, color in enumerate([INK, BLUE, ORANGE, PALE_BLUE, PALE_ORANGE, WHITE]):
        shapes.append(rectangle(INK, 244, 164, 18, 88 + 300 * index, 1038))
        shapes.append(rectangle(color, 240, 160, 16, 90 + 300 * index, 1040))
    return Drawing("Ynot OS identity", 1920, 1280, shapes)


# The path without its ending, the drawing, and the widths of its PNG files.
FAMILY: list[tuple[str, Drawing, tuple[int, ...]]] = [
    ("logo/ynot-os-logo", full(BLUE, ORANGE, BLUE), (1600,)),
    ("logo/ynot-os-logo-on-light", full(BLUE, ORANGE, INK), ()),
    ("logo/ynot-os-logo-on-dark", full(PALE_BLUE, PALE_ORANGE, WHITE), ()),
    ("logo/ynot-os-horizontal", horizontal(BLUE, ORANGE, BLUE), (1600,)),
    ("logo/ynot-os-horizontal-on-light", horizontal(BLUE, ORANGE, INK), ()),
    ("logo/ynot-os-horizontal-on-dark", horizontal(PALE_BLUE, PALE_ORANGE, WHITE), ()),
    ("logo/ynot-os-vertical", vertical(BLUE, ORANGE, BLUE), (1200,)),
    ("monochrome/ynot-os-logo-white", full(WHITE, WHITE, WHITE), (1600,)),
    ("monochrome/ynot-os-logo-ink", full(INK, INK, INK), (1600,)),
    ("monochrome/ynot-os-symbol-white", alone(WHITE, WHITE), (1024,)),
    ("monochrome/ynot-os-symbol-ink", alone(INK, INK), (1024,)),
    ("symbol/ynot-os-symbol", alone(BLUE, ORANGE), (1024,)),
    ("symbol/ynot-os-symbol-small", alone(BLUE, ORANGE, small_symbol), ()),
    ("icon/ynot-os-icon", icon(), (48, 64, 128, 180, 192, 256, 512, 1024)),
    ("icon/ynot-os-icon-small", icon(small_symbol), (16, 32)),
    ("splash/ynot-os-boot-splash", splash(), (1920,)),
    ("wallpaper/ynot-os-wallpaper", wallpaper(), (2560,)),
    ("social/ynot-os-social-preview", social(), (1280,)),
    ("presentation/ynot-os-identity", presentation(), (1920,)),
]


def write() -> None:
    icons = {}
    for name, drawing, widths in FAMILY:
        path = FOLDER / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.with_suffix(".svg").write_text(drawing.svg(), encoding="utf-8", newline="\n")
        for width in widths:
            data = drawing.png(width)
            ending = f"-{width}.png" if name.startswith("icon/") else ".png"
            path.with_name(path.name.removesuffix("-small") + ending).write_bytes(data)
            if name.startswith("icon/"):
                icons[width] = data
        print(f"wrote {name}")
    favicon = encode_ico([(size, icons[size]) for size in (16, 32, 48)])
    (FOLDER / "icon" / "favicon.ico").write_bytes(favicon)


def check() -> None:
    for name, drawing, widths in FAMILY:
        path = (FOLDER / name).with_suffix(".svg")
        text = path.read_text(encoding="utf-8")
        ElementTree.fromstring(text)
        if text != drawing.svg():
            raise SystemExit(f"error: {path} is not what tools/brand.py draws")
        for width in widths:
            ending = f"-{width}.png" if name.startswith("icon/") else ".png"
            image = path.with_name(path.stem.removesuffix("-small") + ending)
            if png_size(image.read_bytes()) != (width, round(drawing.height * width / drawing.width)):
                raise SystemExit(f"error: {image} has the wrong size")
    print(f"{len(FAMILY)} drawings match")


if __name__ == "__main__":
    if sys.argv[1:] == ["check"]:
        check()
    elif not sys.argv[1:]:
        write()
    else:
        raise SystemExit(__doc__)
