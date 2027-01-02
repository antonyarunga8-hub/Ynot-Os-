# Brand guidelines

![The Ynot OS identity](presentation/ynot-os-identity.jpg)

> **Working identity.** "Ynot OS" is a working name, and nobody has searched for similar trademarks yet, neither for the name nor for the symbol. Both are original work, but that search is needed before they are used commercially. See the [vision](../../docs/VISION.md).

## Concept

The symbol is a Y made of four separate pieces around a gap of even width.

- **The diamond is the kernel.** It is small, in the middle, and the only piece in another color.
- **The three bars are programs, services and devices.** They fit the kernel exactly, but never touch it or each other, because the system keeps them apart and they only exchange messages.
- **Three directions, one center:** different kinds of computers, one system. That is the goal, and not yet the [state](../../docs/ROADMAP.md).

## Construction

Every line is horizontal, vertical or at 45 degrees. In the 236 × 208 units of the symbol:

| Part | Size |
|---|---|
| Diamond | 60 from corner to corner, center at 118, 88 |
| Width of the bars | 42 |
| Gap | 14 along an axis, about 10 across |
| Letters | 70 high, lines 14 wide, 12 apart. Drawn for this logo, so no font is needed |

[`tools/brand.py`](../../tools/brand.py) holds these coordinates and writes every SVG, PNG and ICO file. Change the drawing there, never in an image. `python tools/brand.py check` finds files that differ from it.

## Colors

| Name | Hex | Use | Contrast on white | Contrast on ink |
|---|---|---|---|---|
| Ink | `#0B101A` | Dark backgrounds, text. Also the background of the running system | 19.0 | |
| Blue | `#2F73D9` | Bars and name | 4.6 | 4.2 |
| Orange | `#E0661A` | The kernel only | 3.5 | 5.5 |
| Pale blue | `#7FB0FF` | Bars on dark backgrounds | 2.2 | 8.7 |
| Pale orange | `#FF9A4D` | The kernel on dark backgrounds | 2.1 | 9.1 |
| White | `#FFFFFF` | Light backgrounds, bars on dark | | 19.0 |

Do not set small text in orange on white, or in either pale color on white. Their contrast is below 4.5.

## Typography

- The name in the logo is a drawing. Do not type it in a font that looks similar.
- For documents and websites, use the reader's own sans-serif font (`system-ui, sans-serif`), and its monospaced font for code (`ui-monospace, monospace`). That needs no licence and no download.
- The system itself uses its own 5 × 7 pixel font, in `text/src/font.rs`.
- In running text, write **Ynot OS**.

## Which file

| For | File |
|---|---|
| Most uses, on light or dark | `logo/ynot-os-logo.svg` |
| Headers and narrow spaces | `logo/ynot-os-horizontal.svg` |
| Square or tall spaces | `logo/ynot-os-vertical.svg` |
| Only light backgrounds | `logo/*-on-light.svg` |
| Only dark backgrounds | `logo/*-on-dark.svg` |
| One color: print, photographs, colored backgrounds | `monochrome/` |
| Where the name is already present | `symbol/ynot-os-symbol.svg` |
| 32 pixels and less | `symbol/ynot-os-symbol-small.svg`, `icon/ynot-os-icon-small.svg`, `icon/favicon.ico` |
| Applications | `icon/` |
| Starting the system | `splash/`. **Not used by the system yet** |
| Desktop background | `wallpaper/`. The system draws it from the same coordinates |
| Link previews on GitHub | `social/ynot-os-social-preview.png` |

SVG files are the master copies. PNG files are for places that cannot show SVG. JPEG files are only for presentations: they have no transparency and blur sharp edges.

In documents that follow the reader's theme:

```html
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/branding/logo/ynot-os-horizontal-on-dark.svg">
  <img src="assets/branding/logo/ynot-os-horizontal-on-light.svg" alt="Ynot OS" width="420">
</picture>
```

## Space and size

- Keep a space as wide as the diamond, a quarter of the symbol's width, free on all sides. The files in `logo/` and `monochrome/` include less than half of it.
- Smallest sizes: 120 pixels wide for the full logo, 140 for the horizontal one, and 33 for the symbol. Below that, use the small symbol, down to 16.

## Application icon

White bars on a rounded square of ink. The corners have a radius of 22% of the width. Platforms that cut their own shape should get the symbol on a full square of ink instead. The 16 and 32 pixel icons use the small symbol, whose gap is almost twice as wide.

## Do not

- close the gap, or connect the pieces;
- change the color of a single bar, or use orange for anything but the diamond;
- rotate, stretch, outline, or add shadows or gradients;
- put the colored logo on a photograph, or on a background with a contrast below 3;
- place it so that it suggests approval of another product;
- put the logo into a screenshot, or show a drawing as if it were one. See the [snapshot archive](../system-snapshots/README.md).
