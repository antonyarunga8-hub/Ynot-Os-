//! What the display service does with the mouse, apart from drawing and talking
//! to programs. `user/programs/src/bin/display.rs` does the rest.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use ynot_abi::devices::MouseEvent;
use ynot_abi::display::{Event, PointerEvent, Rect};

pub mod windows;

const SHAPE: [&[u8; 12]; 19] = [
    b"#           ",
    b"##          ",
    b"#o#         ",
    b"#oo#        ",
    b"#ooo#       ",
    b"#oooo#      ",
    b"#ooooo#     ",
    b"#oooooo#    ",
    b"#ooooooo#   ",
    b"#oooooooo#  ",
    b"#ooooooooo# ",
    b"#oooooo#####",
    b"#ooo#oo#    ",
    b"#oo##oo#    ",
    b"#o#  #oo#   ",
    b"##   #oo#   ",
    b"#     #oo#  ",
    b"      #oo#  ",
    b"       ##   ",
];

/// The size of the pointer. It points with its top left corner.
pub const SIZE: Rect = Rect::of_size(12, 19);

/// The color of the pointer's pixel, or `None` where it is transparent.
pub fn pixel(x: u32, y: u32) -> Option<u32> {
    match SHAPE.get(y as usize)?.get(x as usize)? {
        b'#' => Some(0),
        b'o' => Some(0xFF_FF_FF),
        _ => None,
    }
}

/// What to tell a client: that the pointer is on its picture, or no longer is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum News {
    At(usize),
    Left(usize),
}

/// The most that one change can cause, in the order in which to tell it.
pub type AllNews = [Option<News>; 3];

/// Knows where the pointer is and which client may know about it.
#[derive(Debug)]
pub struct Pointer {
    width: u32,
    height: u32,
    pub x: u32,
    pub y: u32,
    pub buttons: u8,
    /// Nobody sees it, or hears of it, before the mouse has moved.
    pub is_visible: bool,
    /// Does not change while a button is pressed, other than to nobody.
    owner: Option<usize>,
}

impl Pointer {
    /// Starts in the middle of a screen of this size, which must not be empty.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            x: width / 2,
            y: height / 2,
            buttons: 0,
            is_visible: false,
            owner: None,
        }
    }

    pub fn owner(&self) -> Option<usize> {
        self.owner
    }

    /// What it covers, which can reach over the edge of the screen.
    pub fn area(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            ..SIZE
        }
    }

    /// `hit` finds the client whose picture is in front at a place.
    pub fn feed(
        &mut self,
        event: MouseEvent,
        hit: impl FnOnce(u32, u32) -> Option<usize>,
    ) -> AllNews {
        let was_held = self.buttons != 0;
        let step = |from: u32, by: i16, size: u32| {
            let to = from.saturating_add_signed(by as i32);
            to.min(size - 1)
        };
        self.x = step(self.x, event.x, self.width);
        self.y = step(self.y, event.y, self.height);
        self.buttons = event.buttons;
        self.is_visible = true;
        // Whoever had it hears of the release too.
        let first = self.owner.filter(|_| was_held).map(News::At);
        let before = self.owner;
        let [left, arrived] = self.settle_after(hit, was_held);
        match arrived {
            // The same client, that would otherwise hear nothing.
            None if !was_held && before == self.owner => [before.map(News::At), None, None],
            _ => [first, left, arrived],
        }
    }

    /// The pictures have changed, but the pointer has not.
    pub fn settle(&mut self, hit: impl FnOnce(u32, u32) -> Option<usize>) -> [Option<News>; 2] {
        if !self.is_visible {
            return [None; 2];
        }
        self.settle_after(hit, self.buttons != 0)
    }

    /// `was_held` is whether a button was pressed before.
    fn settle_after(
        &mut self,
        hit: impl FnOnce(u32, u32) -> Option<usize>,
        was_held: bool,
    ) -> [Option<News>; 2] {
        if was_held && self.buttons != 0 {
            return [None; 2];
        }
        let before = self.owner;
        self.owner = hit(self.x, self.y);
        if before == self.owner {
            return [None; 2];
        }
        [before.map(News::Left), self.owner.map(News::At)]
    }

    /// The picture of a client goes, or changes its place. Returns whether that
    /// client has to be told.
    pub fn forget(&mut self, client: usize) -> bool {
        self.owner.take_if(|owner| *owner == client).is_some()
    }
}

const QUEUE: usize = 32;

/// What a client has not asked for yet. Keeps clicks and keys in order, and
/// drops keys if there are too many. The last thing said about the pointer, and
/// about being in front, always arrives.
pub struct Events {
    events: [Event; QUEUE],
    start: usize,
    length: usize,
    last: PointerEvent,
    /// Whether the last event was only a movement, so that another replaces it.
    is_open: bool,
    /// What did not fit.
    late_focus: Option<bool>,
    late_pointer: Option<PointerEvent>,
}

impl Events {
    pub const fn new() -> Self {
        const NOTHING: PointerEvent = PointerEvent {
            present: false,
            buttons: 0,
            x: 0,
            y: 0,
        };
        Self {
            events: [Event::Focus(false); QUEUE],
            start: 0,
            length: 0,
            last: NOTHING,
            is_open: false,
            late_focus: None,
            late_pointer: None,
        }
    }

    pub fn push(&mut self, event: Event) {
        let mut is_movement = false;
        if let Event::Pointer(event) = event {
            if event == self.last {
                return;
            }
            is_movement = event.buttons == self.last.buttons && event.present == self.last.present;
            self.last = event;
        }
        if is_movement && self.is_open && self.length > 0 {
            self.events[(self.start + self.length - 1) % QUEUE] = event;
        } else if self.length < QUEUE {
            self.events[(self.start + self.length) % QUEUE] = event;
            self.length += 1;
            self.is_open = is_movement;
        } else {
            match event {
                Event::Pointer(event) => self.late_pointer = Some(event),
                Event::Focus(is_front) => self.late_focus = Some(is_front),
                Event::Key(_) => {}
            }
        }
    }

    pub fn pop(&mut self) -> Option<Event> {
        self.length = self.length.checked_sub(1)?;
        let event = self.events[self.start];
        self.start = (self.start + 1) % QUEUE;
        let late = match self.late_focus.take() {
            Some(is_front) => Some(Event::Focus(is_front)),
            None => self.late_pointer.take().map(Event::Pointer),
        };
        if let Some(late) = late {
            self.events[(self.start + self.length) % QUEUE] = late;
            self.length += 1;
            self.is_open = false;
        }
        Some(event)
    }
}

impl Default for Events {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::News::{At, Left};
    use super::*;
    use ynot_abi::devices::KeyEvent;

    fn mouse(x: i16, y: i16, buttons: u8) -> MouseEvent {
        MouseEvent { x, y, buttons }
    }

    /// Client 1 has columns 10 to 19, client 2 has 20 to 29.
    fn hit(x: u32, _: u32) -> Option<usize> {
        match x {
            10..20 => Some(1),
            20..30 => Some(2),
            _ => None,
        }
    }

    fn told(news: AllNews) -> Vec<News> {
        news.into_iter().flatten().collect()
    }

    #[test]
    fn stays_on_the_screen() {
        let mut pointer = Pointer::new(100, 50);
        assert_eq!((pointer.x, pointer.y), (50, 25));
        for (x, y, expected) in [
            (i16::MAX, i16::MAX, (99, 49)),
            (-1, -2, (98, 47)),
            (i16::MIN, i16::MIN, (0, 0)),
        ] {
            pointer.feed(mouse(x, y, 0), |_, _| None);
            assert_eq!((pointer.x, pointer.y), expected);
        }
    }

    #[test]
    fn only_the_picture_below_hears_of_it() {
        let mut pointer = Pointer::new(100, 50);
        assert_eq!(pointer.settle(|_, _| Some(7)), [None; 2]);
        assert_eq!(told(pointer.feed(mouse(-10, 0, 0), hit)), []);
        assert_eq!(told(pointer.feed(mouse(-25, 0, 0), hit)), [At(1)]);
        assert_eq!(told(pointer.feed(mouse(1, 0, 0), hit)), [At(1)]);
        assert_eq!(told(pointer.feed(mouse(8, 0, 0), hit)), [Left(1), At(2)]);
        assert_eq!(told(pointer.feed(mouse(50, 0, 0), hit)), [Left(2)]);
        assert_eq!(told(pointer.feed(mouse(1, 0, 0), hit)), []);
    }

    #[test]
    fn a_pressed_button_keeps_the_pointer() {
        let mut pointer = Pointer::new(100, 50);
        pointer.feed(mouse(-35, 0, 0), hit);
        assert_eq!(told(pointer.feed(mouse(0, 0, 1), hit)), [At(1)]);
        assert_eq!(told(pointer.feed(mouse(10, 0, 1), hit)), [At(1)]);
        // Another button does not end it.
        assert_eq!(told(pointer.feed(mouse(0, 0, 3), hit)), [At(1)]);
        assert_eq!(told(pointer.feed(mouse(0, 0, 2), hit)), [At(1)]);
        assert_eq!(pointer.settle(hit), [None; 2]);
        let released = told(pointer.feed(mouse(0, 0, 0), hit));
        assert_eq!(released, [At(1), Left(1), At(2)]);
        // Pressed over nothing, it does nothing anywhere.
        pointer.feed(mouse(50, 0, 0), hit);
        assert_eq!(told(pointer.feed(mouse(0, 0, 1), hit)), []);
        assert_eq!(told(pointer.feed(mouse(-50, 0, 1), hit)), []);
        assert_eq!(told(pointer.feed(mouse(0, 0, 0), hit)), [At(2)]);
        // A release where it was pressed is told once.
        pointer.feed(mouse(0, 0, 1), hit);
        assert_eq!(told(pointer.feed(mouse(0, 0, 0), hit)), [At(2)]);
    }

    #[test]
    fn pictures_can_come_and_go_below_it() {
        let mut pointer = Pointer::new(100, 50);
        pointer.feed(mouse(-35, 0, 0), hit);
        assert_eq!(pointer.settle(|_, _| Some(3)), [Some(Left(1)), Some(At(3))]);
        assert!(!pointer.forget(1));
        assert!(pointer.forget(3));
        assert_eq!(pointer.settle(hit), [None, Some(At(1))]);
        // While a button is pressed, nobody inherits it.
        pointer.feed(mouse(0, 0, 1), hit);
        assert!(pointer.forget(1));
        assert_eq!(pointer.settle(hit), [None; 2]);
        assert_eq!(told(pointer.feed(mouse(1, 0, 1), hit)), []);
        assert_eq!(told(pointer.feed(mouse(0, 0, 0), hit)), [At(1)]);
    }

    #[test]
    fn unread_movements_are_replaced_and_the_rest_kept() {
        let at = |x, buttons| {
            Event::Pointer(PointerEvent {
                present: true,
                buttons,
                x,
                y: 0,
            })
        };
        let key = |code| {
            Event::Key(KeyEvent {
                code,
                extended: false,
                pressed: true,
                character: 0,
            })
        };
        let gone = Event::Pointer(PointerEvent::default());
        let mut events = Events::new();
        for event in [gone, at(1, 0), at(2, 0), at(3, 0), at(3, 1), at(4, 1)] {
            events.push(event);
        }
        for event in [at(5, 1), at(5, 0), at(6, 0), key(1), at(7, 0), gone] {
            events.push(event);
        }
        let drain =
            |events: &mut Events| -> Vec<Event> { core::iter::from_fn(|| events.pop()).collect() };
        // Nothing moves across a key.
        let expected = [
            at(1, 0),
            at(3, 0),
            at(3, 1),
            at(5, 1),
            at(5, 0),
            at(6, 0),
            key(1),
            at(7, 0),
            gone,
        ];
        assert_eq!(drain(&mut events), expected);
        for step in 0..100 {
            events.push(at(step, step as u8 % 2));
            events.push(key(step as u8));
        }
        events.push(Event::Focus(true));
        events.push(Event::Focus(false));
        let all = drain(&mut events);
        assert_eq!(all.len(), QUEUE + 2);
        assert_eq!(all[..3], [at(0, 0), key(0), at(1, 1)]);
        assert_eq!(all[QUEUE..], [Event::Focus(false), at(99, 1)]);
    }

    #[test]
    fn the_shape_fits_its_size() {
        assert_eq!((pixel(0, 0), pixel(1, 2)), (Some(0), Some(0xFF_FF_FF)));
        assert_eq!(
            (pixel(1, 0), pixel(12, 0), pixel(0, 19)),
            (None, None, None)
        );
        assert!((0..SIZE.height).all(|y| (0..SIZE.width).any(|x| pixel(x, y).is_some())));
    }
}
