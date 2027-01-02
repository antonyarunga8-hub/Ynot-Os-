//! What the desktop looks like and what it does with the mouse, apart from
//! talking to other programs. `user/programs/src/bin/desktop.rs` does the rest.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use ynot_abi::devices::buttons;
use ynot_abi::display::{PointerEvent, Rect};
use ynot_abi::is_program_name;

pub mod wallpaper;

/// The most tiles that there can be.
pub const MAX_TILES: usize = 16;
/// The size of a tile.
pub const TILE: Rect = Rect::of_size(128, 96);
/// Between tiles, and around them.
const GAP: u32 = 12;

/// The names in a list with one on each line. Empty lines are skipped, and so is
/// what no program can be called.
pub fn names(list: &[u8]) -> impl Iterator<Item = &[u8]> {
    list.split(|byte| *byte == b'\n')
        .map(<[u8]>::trim_ascii)
        .filter(|name| is_program_name(name))
        .take(MAX_TILES)
}

/// Where a tile is, in columns from the top left corner. `None` if there is no
/// room for it.
pub fn tile(index: usize, width: u32, height: u32) -> Option<Rect> {
    let rows = height.checked_sub(GAP)? / (TILE.height + GAP);
    let (column, row) = (
        (index as u32).checked_div(rows)?,
        (index as u32).checked_rem(rows)?,
    );
    let place = Rect {
        x: GAP + column * (TILE.width + GAP),
        y: GAP + row * (TILE.height + GAP),
        ..TILE
    };
    place.is_inside(width, height).then_some(place)
}

/// How a tile looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Idle,
    /// The pointer is on it.
    Hovered,
    /// A release here starts the program.
    Pressed,
}

/// Turns what the pointer does into clicks.
#[derive(Debug, Default)]
pub struct Clicks {
    /// The tile below the pointer.
    over: Option<usize>,
    /// Where the left button was pressed. Does not change until it is released.
    pressed: Option<usize>,
    held: u8,
}

impl Clicks {
    /// `hit` finds the tile at a place. Returns the tile that was clicked, which
    /// means pressed and released on the same one with nothing else held.
    pub fn feed(
        &mut self,
        event: PointerEvent,
        hit: impl FnOnce(i32, i32) -> Option<usize>,
    ) -> Option<usize> {
        let before = self.held;
        self.over = if event.present {
            hit(event.x, event.y)
        } else {
            None
        };
        self.held = event.buttons;
        match (before, event.buttons) {
            (0, buttons::LEFT) => self.pressed = self.over,
            // Only the button that it began with.
            (_, 0) => return self.pressed.take().filter(|tile| self.over == Some(*tile)),
            (_, buttons::LEFT) => {}
            _ => self.pressed = None,
        }
        None
    }

    pub fn state(&self, tile: usize) -> State {
        match (self.over == Some(tile), self.pressed) {
            (true, Some(pressed)) if pressed == tile => State::Pressed,
            (true, None) if self.held == 0 => State::Hovered,
            _ => State::Idle,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_hold_only_what_can_be_started() {
        let list = b"paint\r\n\n  mandelbrot \n../init\nPaint\na name\nabcdefghijklmnopq\nx-1";
        let found: Vec<_> = names(list).collect();
        assert_eq!(found, [&b"paint"[..], b"mandelbrot", b"x-1"]);
        assert_eq!(names(&b"a\n".repeat(99)).count(), MAX_TILES);
        assert_eq!(names(b"").count(), 0);
    }

    #[test]
    fn tiles_are_on_the_screen_and_apart() {
        for (width, height) in [(1280, 800), (800, 600), (640, 480), (300, 130)] {
            let tiles: Vec<_> = (0..MAX_TILES)
                .map_while(|index| tile(index, width, height))
                .collect();
            assert!(!tiles.is_empty());
            for (index, a) in tiles.iter().enumerate() {
                assert!(a.is_inside(width, height));
                assert!(tiles[..index].iter().all(|b| a.intersection(b).is_none()));
            }
        }
        assert_eq!(
            tile(0, 1280, 800),
            Some(Rect {
                x: 12,
                y: 12,
                ..TILE
            })
        );
        // The next column.
        assert_eq!(tile(7, 1280, 800).unwrap().x, 152);
        for (width, height) in [(100, 800), (1280, 90), (1280, 5), (0, 0)] {
            assert_eq!(tile(0, width, height), None);
        }
    }

    /// Tile 1 is at 0 to 9, and tile 2 at 10 to 19.
    fn feed(clicks: &mut Clicks, x: i32, buttons: u8) -> Option<usize> {
        let event = PointerEvent {
            present: true,
            buttons,
            x,
            y: 0,
        };
        clicks.feed(event, |x, _| match x {
            0..10 => Some(1),
            10..20 => Some(2),
            _ => None,
        })
    }

    #[test]
    fn a_click_begins_and_ends_on_one_tile() {
        let mut clicks = Clicks::default();
        assert_eq!(feed(&mut clicks, 5, 0), None);
        assert_eq!(clicks.state(1), State::Hovered);
        assert_eq!(feed(&mut clicks, 5, 1), None);
        assert_eq!(
            (clicks.state(1), clicks.state(2)),
            (State::Pressed, State::Idle)
        );
        assert_eq!(feed(&mut clicks, 6, 0), Some(1));
        assert_eq!(clicks.state(1), State::Hovered);
        // A second click is another one.
        feed(&mut clicks, 6, 1);
        assert_eq!(feed(&mut clicks, 6, 0), Some(1));
        // Let go somewhere else.
        for other in [15, 50] {
            feed(&mut clicks, 5, 1);
            assert_eq!(feed(&mut clicks, other, 1), None);
            assert_eq!(
                (clicks.state(1), clicks.state(2)),
                (State::Idle, State::Idle)
            );
            assert_eq!(feed(&mut clicks, other, 0), None);
        }
        // There and back.
        feed(&mut clicks, 5, 1);
        feed(&mut clicks, 50, 1);
        assert_eq!(feed(&mut clicks, 5, 0), Some(1));
        // Pressed on nothing.
        feed(&mut clicks, 50, 1);
        assert_eq!(feed(&mut clicks, 5, 1), None);
        assert_eq!(clicks.state(1), State::Idle);
        assert_eq!(feed(&mut clicks, 5, 0), None);
    }

    #[test]
    fn only_the_left_button_clicks() {
        let mut clicks = Clicks::default();
        for others in [[2, 2], [3, 1], [3, 2], [1, 3]] {
            for buttons in others {
                assert_eq!(feed(&mut clicks, 5, buttons), None);
            }
            assert_eq!(feed(&mut clicks, 5, 0), None, "{others:?}");
        }
        // The pointer went to a window, or the window came to the pointer.
        feed(&mut clicks, 5, 1);
        assert_eq!(clicks.feed(PointerEvent::default(), |_, _| Some(1)), None);
        assert_eq!(clicks.state(1), State::Idle);
        assert_eq!(feed(&mut clicks, 5, 0), None);
    }
}
