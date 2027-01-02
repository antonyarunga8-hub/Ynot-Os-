//! The picture behind everything, which is `wallpaper` in `tools/brand.py`: the
//! symbol of Ynot OS, larger than the screen and hardly lighter than it, so that
//! windows stay easy to read.
//!
//! It is calculated, so it is sharp on every screen. `tools/ynot.py` compares it
//! with the original.

const INK: u32 = 0x0B_10_1A;
const ARMS: u32 = 0x12_1A_29;
const KERNEL: u32 = 0x2A_1E_1A;

/// A pixel is the average of this many places in each direction.
const PLACES: i64 = 4;

/// What is at a place of the symbol, as in `symbol` in `tools/brand.py`. A
/// length of one there is `unit` here.
fn color_at(x: i64, y: i64, unit: i64) -> u32 {
    let from_middle = (x - 118 * unit).abs();
    if from_middle + (y - 88 * unit).abs() <= 30 * unit {
        return KERNEL;
    }
    // The left arm, and the right one in a mirror.
    let x = 118 * unit - from_middle;
    let is_arm = y >= 0 && (0..=60 * unit).contains(&(x - y)) && x + y <= 162 * unit;
    let is_stem = from_middle <= 21 * unit && y <= 208 * unit && y >= 132 * unit - from_middle;
    if is_arm || is_stem { ARMS } else { INK }
}

/// The color of a pixel on a screen of this size.
pub fn pixel(x: u32, y: u32, width: u32, height: u32) -> u32 {
    let (width, height) = (width as i64, height as i64);
    // The original is 1440 high and has the symbol at -140 from the top, eight
    // times as large. So one unit of the symbol is height / 180 pixels here.
    // Everything is multiplied by 180 and by twice the number of places.
    let unit = 2 * PLACES * height;
    let at = |place: i64, x: u32| (2 * PLACES * x as i64 + 2 * place + 1) * 180;
    let across = |place| at(place, x) - PLACES * width * 180 + 118 * unit;
    let down = |place| at(place, y) + 2 * PLACES * height * 35 / 2;
    let color = |a, b| color_at(across(a), down(b), unit);

    // Most pixels have one color.
    const LAST: i64 = PLACES - 1;
    let corner = color(0, 0);
    if [(LAST, 0), (0, LAST), (LAST, LAST)]
        .iter()
        .all(|(a, b)| color(*a, *b) == corner)
    {
        return corner;
    }
    let mut sums = [0; 3];
    for (a, b) in (0..PLACES).flat_map(|a| (0..PLACES).map(move |b| (a, b))) {
        let [_, parts @ ..] = color(a, b).to_be_bytes();
        for (sum, part) in sums.iter_mut().zip(parts) {
            *sum += part as u32;
        }
    }
    let count = (PLACES * PLACES) as u32;
    sums.iter()
        .fold(0, |color, sum| (color << 8) | ((sum + count / 2) / count))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn has_every_part_and_is_the_same_on_both_sides() {
        for (width, height) in [(1280, 800), (800, 600), (1920, 1080), (641, 480), (1, 1)] {
            let mut seen = [false; 3];
            for y in (0..height).step_by(7) {
                for x in 0..width {
                    let color = pixel(x, y, width, height);
                    assert_eq!(color, pixel(width - 1 - x, y, width, height));
                    for (seen, part) in seen.iter_mut().zip([INK, ARMS, KERNEL]) {
                        *seen |= color == part;
                    }
                }
            }
            assert!(width == 1 || seen == [true; 3], "{width} x {height}");
        }
    }

    #[test]
    fn edges_are_between_the_colors() {
        let row: Vec<u32> = (0..1280).map(|x| pixel(x, 10, 1280, 800)).collect();
        let blue = |color: u32| color & 0xFF;
        assert!(
            row.iter()
                .all(|color| (0x1A..=0x29).contains(&blue(*color)))
        );
        assert!(row.iter().any(|color| ![INK, ARMS].contains(color)));
        // The largest screen that the display service accepts.
        pixel(4095, 4095, 4096, 4096);
    }
}
