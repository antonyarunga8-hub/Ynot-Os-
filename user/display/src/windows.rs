//! Where windows are, what they look like around the picture, and which one is
//! in front.

use ynot_abi::devices::KeyEvent;
use ynot_abi::display::Rect;
use ynot_text::{CELL_WIDTH, GLYPH_HEIGHT, GLYPH_WIDTH, glyph};

/// The height of the title, and the width of the cross in it.
pub const BAR: u32 = 28;
/// On the other three sides.
pub const BORDER: u32 = 2;

const FRONT: u32 = 0x2B_6C_C4;
const BACK: u32 = 0x3A_42_52;
/// Contrast of at least 5:1 against both.
const TEXT: u32 = 0xFF_FF_FF;

const SCALE: usize = 2;
const TITLE_X: u32 = 10;
const TITLE_Y: u32 = (BAR - (GLYPH_HEIGHT * SCALE) as u32) / 2;
/// The cross is this far from the edges of its square.
const CROSS: u32 = 9;

/// The largest picture that fits on a screen with its frame.
pub fn largest(width: u32, height: u32) -> Option<(u32, u32)> {
    let (width, height) = (
        width.checked_sub(2 * BORDER)?,
        height.checked_sub(BAR + BORDER)?,
    );
    (width > 0 && height > 0).then_some((width, height))
}

/// A picture with its frame. The picture must not touch the edge of the screen.
pub fn frame(picture: &Rect) -> Rect {
    Rect {
        x: picture.x - BORDER,
        y: picture.y - BAR,
        width: picture.width + 2 * BORDER,
        height: picture.height + BAR + BORDER,
    }
}

/// Where a picture goes if the corner of its frame should be at a place. All of
/// the frame stays on the screen, for which it must be small enough.
pub fn picture_at(size: Rect, x: i64, y: i64, width: u32, height: u32) -> Rect {
    let clamp = |place: i64, size: u32, limit: u32| place.clamp(0, (limit - size) as i64) as u32;
    Rect {
        x: clamp(x, size.width + 2 * BORDER, width) + BORDER,
        y: clamp(y, size.height + BAR + BORDER, height) + BAR,
        ..size
    }
}

/// The first window is in the middle, and others are a little further down, so
/// that every title can be seen.
pub fn first_place(size: Rect, others: usize, width: u32, height: u32) -> Rect {
    let framed = Rect::of_size(size.width + 2 * BORDER, size.height + BAR + BORDER);
    let middle = framed.centred_in(width, height);
    let step = (others % 8) as i64 * BAR as i64;
    picture_at(
        size,
        middle.x as i64 + step,
        middle.y as i64 + step,
        width,
        height,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Picture,
    /// Moves the window.
    Title,
    Cross,
    Border,
}

/// The part of a window that is at a place, if any.
pub fn part_at(picture: &Rect, can_close: bool, x: u32, y: u32) -> Option<Part> {
    let has = |r: &Rect| (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y);
    let frame = frame(picture);
    if !has(&frame) {
        return None;
    }
    Some(if has(picture) {
        Part::Picture
    } else if y >= picture.y {
        Part::Border
    } else if can_close && x >= frame.x + frame.width - BAR {
        Part::Cross
    } else {
        Part::Title
    })
}

/// What the frame shows.
#[derive(Clone, Copy)]
pub struct Look<'a> {
    pub title: &'a [u8],
    pub can_close: bool,
    pub is_front: bool,
}

/// The color of a pixel of the frame, counted from its corner.
fn frame_pixel(look: &Look, width: u32, x: u32, y: u32) -> u32 {
    let color = if look.is_front { FRONT } else { BACK };
    if y >= BAR {
        return color;
    }
    let button = width.saturating_sub(if look.can_close { BAR } else { 0 });
    if x >= button {
        let (x, y) = (x - button, y);
        let inside = CROSS..BAR - CROSS;
        let is_cross = inside.contains(&x)
            && inside.contains(&y)
            && (x.abs_diff(y) <= 1 || (x + y).abs_diff(BAR - 1) <= 1);
        return if is_cross { TEXT } else { color };
    }
    let is_text = || {
        let (x, y) = (x.checked_sub(TITLE_X)?, y.checked_sub(TITLE_Y)?);
        let (x, y) = (x as usize / SCALE, y as usize / SCALE);
        let (index, x) = (x / CELL_WIDTH, x % CELL_WIDTH);
        // Letters that do not fit are left out.
        let end = TITLE_X as usize + ((index + 1) * CELL_WIDTH) * SCALE;
        if x >= GLYPH_WIDTH || end > button as usize {
            return None;
        }
        let row = glyph(*look.title.get(index)?).get(y)?;
        (row >> (GLYPH_WIDTH - 1 - x) & 1 == 1).then_some(())
    };
    if is_text().is_some() { TEXT } else { color }
}

/// Draws the frame's part of a row of pixels that begins at `start`. Leaves the
/// picture alone.
pub fn draw_frame(look: &Look, picture: &Rect, start: u32, y: u32, row: &mut [u32]) {
    let frame = frame(picture);
    let line = Rect {
        x: start,
        y,
        width: row.len() as u32,
        height: 1,
    };
    let Some(both) = frame.intersection(&line) else {
        return;
    };
    let is_beside_picture = (picture.y..picture.y + picture.height).contains(&y);
    let mut x = both.x;
    while x < both.x + both.width {
        if is_beside_picture && (picture.x..picture.x + picture.width).contains(&x) {
            x = picture.x + picture.width;
            continue;
        }
        row[(x - start) as usize] = frame_pixel(look, frame.width, x - frame.x, y - frame.y);
        x += 1;
    }
}

/// The windows that are open, from the back to the front.
pub struct Stack<const N: usize> {
    windows: [usize; N],
    length: usize,
}

impl<const N: usize> Stack<N> {
    pub const fn new() -> Self {
        Self {
            windows: [0; N],
            length: 0,
        }
    }

    pub fn windows(&self) -> &[usize] {
        &self.windows[..self.length]
    }

    pub fn front(&self) -> Option<usize> {
        self.windows().last().copied()
    }

    pub fn remove(&mut self, window: usize) {
        if let Some(place) = self.windows().iter().position(|w| *w == window) {
            self.windows.copy_within(place + 1..self.length, place);
            self.length -= 1;
        }
    }

    /// Moves a window to the front, or adds it there.
    pub fn raise(&mut self, window: usize) {
        self.remove(window);
        self.windows[self.length] = window;
        self.length += 1;
    }

    /// Moves a window to the back, or adds it there.
    pub fn lower(&mut self, window: usize) {
        self.remove(window);
        self.windows.copy_within(..self.length, 1);
        self.windows[0] = window;
        self.length += 1;
    }
}

impl<const N: usize> Default for Stack<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// Finds Alt+Tab among the keys.
#[derive(Debug, Default)]
pub struct Shortcut {
    /// Left and right.
    alt: [bool; 2],
    is_tab_down: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyUse {
    /// For the window in front.
    Forward,
    /// The next window comes to the front.
    Switch,
    /// Belongs to the shortcut.
    Nothing,
}

impl Shortcut {
    pub fn feed(&mut self, key: &KeyEvent) -> KeyUse {
        const ALT: u8 = 0x38;
        const TAB: u8 = 0x0F;
        match key.code {
            ALT => self.alt[key.extended as usize] = key.pressed,
            TAB if key.pressed && self.alt.contains(&true) => {
                self.is_tab_down = true;
                return KeyUse::Switch;
            }
            TAB if !key.pressed && core::mem::take(&mut self.is_tab_down) => {
                return KeyUse::Nothing;
            }
            _ => {}
        }
        KeyUse::Forward
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOOK: Look = Look {
        title: b"T",
        can_close: true,
        is_front: true,
    };

    #[test]
    fn frames_stay_on_the_screen() {
        let size = Rect::of_size(100, 50);
        for (x, y) in [(0, 0), (-5, 1 << 40), (i64::MIN, i64::MAX), (300, 100)] {
            let frame = frame(&picture_at(size, x, y, 400, 300));
            assert_eq!((frame.width, frame.height), (104, 80));
            assert!(frame.is_inside(400, 300));
        }
        for others in 0..20 {
            assert!(frame(&first_place(size, others, 400, 300)).is_inside(400, 300));
        }
        let (width, height) = largest(400, 300).unwrap();
        let all = frame(&first_place(Rect::of_size(width, height), 3, 400, 300));
        assert_eq!(all, Rect::of_size(400, 300));
        assert_eq!(largest(4, 300), None);
        assert_eq!(largest(400, 30), None);
    }

    #[test]
    fn every_place_is_one_part() {
        let picture = Rect {
            x: 12,
            y: 38,
            width: 60,
            height: 20,
        };
        let part = |x, y| part_at(&picture, true, x, y);
        assert_eq!(part(12, 38), Some(Part::Picture));
        assert_eq!(part(71, 57), Some(Part::Picture));
        assert_eq!(part(11, 38), Some(Part::Border));
        assert_eq!(part(30, 59), Some(Part::Border));
        assert_eq!(part(10, 10), Some(Part::Title));
        assert_eq!(part(45, 37), Some(Part::Title));
        assert_eq!(part(46, 10), Some(Part::Cross));
        assert_eq!(part(73, 37), Some(Part::Cross));
        assert_eq!(part_at(&picture, false, 73, 37), Some(Part::Title));
        for (x, y) in [(9, 40), (74, 40), (30, 9), (30, 60)] {
            assert_eq!(part(x, y), None);
        }
    }

    #[test]
    fn frames_leave_the_picture_alone_whatever_part_is_drawn() {
        let picture = Rect {
            x: 12,
            y: 38,
            width: 60,
            height: 20,
        };
        const NOTHING: u32 = 1;
        for y in 0..70 {
            let mut whole = [NOTHING; 90];
            draw_frame(&LOOK, &picture, 0, y, &mut whole);
            for x in 0..90 {
                let part = part_at(&picture, true, x, y);
                let is_drawn = !matches!(part, None | Some(Part::Picture));
                assert_eq!(whole[x as usize] != NOTHING, is_drawn, "{x} {y}");
            }
            // Any piece looks the same as in the whole.
            for start in [0, 5, 11, 40, 73] {
                let mut piece = [NOTHING; 13];
                draw_frame(&LOOK, &picture, start, y, &mut piece);
                assert_eq!(piece, whole[start as usize..][..13]);
            }
        }
    }

    #[test]
    fn titles_are_cut_off_before_the_cross() {
        let long = Look {
            title: &[b'#'; 16],
            ..LOOK
        };
        let bright =
            |look: &Look, width, x| (TITLE_Y..BAR).any(|y| frame_pixel(look, width, x, y) == TEXT);
        // Room for three letters, and then the cross.
        let width = TITLE_X + 3 * 12 + 5 + BAR;
        let letters = (0..width - BAR).filter(|x| bright(&long, width, *x));
        assert_eq!(letters.max(), Some(TITLE_X + 3 * 12 - 3));
        assert!((width - BAR..width).any(|x| bright(&LOOK, width, x)));
        let without = Look {
            can_close: false,
            ..LOOK
        };
        assert!(!(width - BAR..width).any(|x| bright(&without, width, x)));
        // Narrower than the cross.
        for x in 0..5 {
            frame_pixel(&long, 5, x, 3);
        }
    }

    #[test]
    fn windows_change_their_order() {
        let mut stack = Stack::<4>::new();
        assert_eq!(stack.front(), None);
        for window in [3, 1, 2, 0] {
            stack.raise(window);
        }
        assert_eq!(stack.windows(), [3, 1, 2, 0]);
        stack.raise(1);
        assert_eq!(stack.windows(), [3, 2, 0, 1]);
        stack.lower(0);
        assert_eq!(stack.windows(), [0, 3, 2, 1]);
        stack.remove(1);
        stack.remove(1);
        assert_eq!((stack.windows(), stack.front()), (&[0, 3, 2][..], Some(2)));
        stack.lower(1);
        assert_eq!(stack.windows(), [1, 0, 3, 2]);
    }

    #[test]
    fn alt_and_tab_switch_windows() {
        let key = |code, extended, pressed| KeyEvent {
            code,
            extended,
            pressed,
            character: 0,
        };
        let mut shortcut = Shortcut::default();
        let mut uses = |keys: &[KeyEvent]| -> Vec<KeyUse> {
            keys.iter().map(|key| shortcut.feed(key)).collect()
        };
        use KeyUse::{Forward, Nothing, Switch};
        let (tab, no_tab) = (key(0x0F, false, true), key(0x0F, false, false));
        assert_eq!(uses(&[tab, no_tab]), [Forward, Forward]);
        for side in [false, true] {
            let (alt, no_alt) = (key(0x38, side, true), key(0x38, side, false));
            let all = [alt, tab, no_tab, tab, no_alt, no_tab, tab, no_tab];
            let expected = [
                Forward, Switch, Nothing, Switch, Forward, Nothing, Forward, Forward,
            ];
            assert_eq!(uses(&all), expected);
        }
    }
}
