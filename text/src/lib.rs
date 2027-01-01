//! A text console drawn on a pixel surface. The kernel uses it for its log, and
//! the console for its window.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

mod font;

use core::fmt;
pub use font::{GLYPH_HEIGHT, GLYPH_WIDTH, glyph};
use ynot_abi::devices::screen;

/// With blank pixels, before scaling, around each glyph cell.
pub const CELL_WIDTH: usize = GLYPH_WIDTH + 1;
pub const CELL_HEIGHT: usize = GLYPH_HEIGHT + 3;
/// Around all of the text.
pub const MARGIN: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

pub const BACKGROUND: Color = Color {
    r: 0x0B,
    g: 0x10,
    b: 0x1A,
};
/// 15:1 contrast against [`BACKGROUND`], above the WCAG AAA threshold of 7:1.
pub const FOREGROUND: Color = Color {
    r: 0xE6,
    g: 0xEA,
    b: 0xF0,
};

/// The size of a pixel of the font on a screen of this width.
pub const fn scale_for(width: usize) -> usize {
    if width >= 1000 { 2 } else { 1 }
}

pub trait Surface {
    fn width(&self) -> usize;
    fn height(&self) -> usize;
    /// Fills a rectangle. Implementations must clip to their bounds.
    fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Color);
}

/// `COLUMNS` and `ROWS` are the most that it can use of a large surface.
pub struct Console<S, const COLUMNS: usize = 200, const ROWS: usize = 120> {
    surface: S,
    scale: usize,
    columns: usize,
    rows: usize,
    column: usize,
    row: usize,
    /// What is on screen, so scrolling never reads slow framebuffer memory.
    cells: [[u8; COLUMNS]; ROWS],
    /// The row continues the one above it.
    continues: [bool; ROWS],
    /// Something else is on the screen, so only `cells` change.
    covered: bool,
}

impl<S: Surface, const COLUMNS: usize, const ROWS: usize> Console<S, COLUMNS, ROWS> {
    /// `None` if the surface is too small for even one character.
    pub fn new(mut surface: S, scale: usize) -> Option<Self> {
        let (width, height) = (surface.width(), surface.height());
        let fit = |pixels: usize, cell: usize, max: usize| {
            (pixels.saturating_sub(2 * MARGIN) / (cell * scale)).min(max)
        };
        let columns = fit(width, CELL_WIDTH, COLUMNS);
        let rows = fit(height, CELL_HEIGHT, ROWS);
        if columns == 0 || rows == 0 {
            return None;
        }
        surface.fill(0, 0, width, height, BACKGROUND);
        Some(Self {
            surface,
            scale,
            columns,
            rows,
            column: 0,
            row: 0,
            cells: [[b' '; COLUMNS]; ROWS],
            continues: [false; ROWS],
            covered: false,
        })
    }

    fn set_cell(&mut self, column: usize, row: usize, byte: u8) {
        if self.cells[row][column] == byte {
            return;
        }
        self.cells[row][column] = byte;
        if !self.covered {
            self.draw_cell(column, row);
        }
    }

    fn draw_cell(&mut self, column: usize, row: usize) {
        let byte = self.cells[row][column];
        let scale = self.scale;
        let x = MARGIN + column * CELL_WIDTH * scale;
        let y = MARGIN + row * CELL_HEIGHT * scale;
        self.surface
            .fill(x, y, CELL_WIDTH * scale, CELL_HEIGHT * scale, BACKGROUND);
        for (dy, bits) in glyph(byte).iter().enumerate() {
            for dx in 0..GLYPH_WIDTH {
                if bits >> (GLYPH_WIDTH - 1 - dx) & 1 == 1 {
                    self.surface
                        .fill(x + dx * scale, y + dy * scale, scale, scale, FOREGROUND);
                }
            }
        }
    }

    /// For drawing something else, after [`Self::cover`].
    pub fn surface(&mut self) -> &mut S {
        &mut self.surface
    }

    /// Stops drawing, but remembers what should be on the screen.
    pub fn cover(&mut self) {
        self.covered = true;
    }

    /// Draws everything again, if it was covered.
    pub fn uncover(&mut self) {
        if !core::mem::take(&mut self.covered) {
            return;
        }
        let (width, height) = (self.surface.width(), self.surface.height());
        self.surface.fill(0, 0, width, height, BACKGROUND);
        for row in 0..self.rows {
            for column in 0..self.columns {
                if self.cells[row][column] != b' ' {
                    self.draw_cell(column, row);
                }
            }
        }
    }

    /// `continues` is whether the line goes on, for lack of room.
    fn newline(&mut self, continues: bool) {
        self.column = 0;
        if self.row + 1 < self.rows {
            self.row += 1;
            self.continues[self.row] = continues;
            return;
        }
        self.continues.copy_within(1..self.rows, 0);
        self.continues[self.row] = continues;
        for row in 0..self.rows {
            for column in 0..self.columns {
                let below = if row + 1 < self.rows {
                    self.cells[row + 1][column]
                } else {
                    b' '
                };
                self.set_cell(column, row, below);
            }
        }
    }

    fn put(&mut self, character: char) {
        if character == '\n' {
            return self.newline(false);
        }
        if self.column == self.columns {
            self.newline(true);
        }
        let byte = match character {
            ' '..='~' => character as u8,
            _ => b'?',
        };
        self.set_cell(self.column, self.row, byte);
        self.column += 1;
    }

    /// Removes the last character of the current line, across rows if need be.
    fn erase(&mut self) {
        if self.column == 0 && self.row > 0 && self.continues[self.row] {
            self.row -= 1;
            self.column = self.columns;
        }
        if self.column > 0 {
            self.column -= 1;
            self.set_cell(self.column, self.row, b' ');
        }
    }

    fn clear(&mut self) {
        for row in 0..self.rows {
            for column in 0..self.columns {
                self.set_cell(column, row, b' ');
            }
        }
        (self.column, self.row) = (0, 0);
        self.continues = [false; ROWS];
    }

    /// Text from a program, which can also erase and clear.
    pub fn write_text(&mut self, text: &[u8]) {
        for byte in text {
            match *byte {
                screen::ERASE => self.erase(),
                screen::CLEAR => self.clear(),
                byte if byte.is_ascii() => self.put(byte as char),
                _ => self.put('?'),
            }
        }
    }

    /// Starts a new line, unless the current one is empty.
    pub fn finish_line(&mut self) {
        if self.column > 0 {
            self.newline(false);
        }
    }
}

impl<S: Surface, const COLUMNS: usize, const ROWS: usize> fmt::Write for Console<S, COLUMNS, ROWS> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        text.chars().for_each(|c| self.put(c));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::fmt::Write;

    struct Memory {
        width: usize,
        height: usize,
        lit: Vec<bool>,
    }

    impl Memory {
        fn new(width: usize, height: usize) -> Self {
            Self {
                width,
                height,
                lit: vec![false; width * height],
            }
        }
    }

    impl Surface for Memory {
        fn width(&self) -> usize {
            self.width
        }
        fn height(&self) -> usize {
            self.height
        }
        fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Color) {
            // Stricter than the trait requires: the console must stay in bounds.
            assert!(x + width <= self.width && y + height <= self.height);
            for row in y..y + height {
                for column in x..x + width {
                    self.lit[row * self.width + column] = color == FOREGROUND;
                }
            }
        }
    }

    fn line<S: Surface>(console: &Console<S>, row: usize) -> String {
        let cells = &console.cells[row][..console.columns];
        String::from_utf8(cells.to_vec()).unwrap().trim_end().into()
    }

    // 10 columns by 3 rows at scale 1.
    fn small() -> Console<Memory> {
        Console::new(Memory::new(76, 46), 1).unwrap()
    }

    #[test]
    fn wraps_and_scrolls() {
        let mut c = small();
        assert_eq!((c.columns, c.rows), (10, 3));
        c.write_str("0123456789ab\nsecond\nthird").unwrap();
        assert_eq!(
            [line(&c, 0), line(&c, 1), line(&c, 2)],
            ["ab", "second", "third"]
        );
    }

    #[test]
    fn scrolled_pixels_match_a_fresh_render() {
        let mut scrolled = small();
        scrolled.write_str("gone\nA\nB\nC").unwrap();
        let mut fresh = small();
        fresh.write_str("A\nB\nC").unwrap();
        assert!(scrolled.surface.lit == fresh.surface.lit);
        assert!(fresh.surface.lit.contains(&true));
    }

    #[test]
    fn programs_can_erase_and_clear() {
        let mut c = small();
        c.write_text(b"ab\ncd\x08\x08\x08\x08e");
        // Erasing stops at the start of the line.
        assert_eq!([line(&c, 0), line(&c, 1)], ["ab", "e"]);
        c.write_text(b"\x0Cxy\xFF\x1B\r");
        assert_eq!([line(&c, 0), line(&c, 1)], ["xy???", ""]);
        c.finish_line();
        c.finish_line();
        c.write_text(b"z");
        assert_eq!(line(&c, 1), "z");
    }

    #[test]
    fn erasing_goes_back_over_wrapped_rows() {
        let mut c = small();
        // The second line wraps, and scrolls the first one away.
        c.write_text(b"first\n0123456789abcdefghijABCDE");
        assert_eq!([line(&c, 0), line(&c, 2)], ["0123456789", "ABCDE"]);
        c.write_text(&[8; 24]);
        assert_eq!([line(&c, 0), line(&c, 1), line(&c, 2)], ["0", "", ""]);
        c.write_text(&[8; 24]);
        c.write_text(b"x");
        assert_eq!(line(&c, 0), "x");
        // A fresh screen looks the same, so nothing was left behind.
        let mut fresh = small();
        fresh.write_text(b"x");
        assert!(c.surface.lit == fresh.surface.lit);
    }

    #[test]
    fn text_comes_back_after_being_covered() {
        let mut c = small();
        c.write_text(b"before");
        c.cover();
        let (width, height) = (c.surface.width, c.surface.height);
        c.surface().fill(0, 0, width, height, FOREGROUND);
        c.write_text(b"\nduring");
        assert!(c.surface.lit.iter().all(|lit| *lit), "text on a picture");
        c.uncover();
        let mut fresh = small();
        fresh.write_text(b"before\nduring");
        assert!(c.surface.lit == fresh.surface.lit);
        // Later text appears at once, and uncovering again changes nothing.
        c.write_text(b"!");
        fresh.write_text(b"!");
        c.uncover();
        assert!(c.surface.lit == fresh.surface.lit);
    }

    #[test]
    fn unprintable_characters_become_question_marks() {
        let mut c = small();
        c.write_str("a\u{e9}\u{7}b").unwrap();
        assert_eq!(line(&c, 0), "a??b");
    }

    #[test]
    fn extreme_surface_sizes_are_handled() {
        assert!(Console::<_>::new(Memory::new(10, 10), 1).is_none());
        let mut c = Console::<_>::new(Memory::new(5000, 3000), 2).unwrap();
        for _ in 0..130 {
            c.write_str(&"x".repeat(200 + 1)).unwrap();
        }
    }
}
