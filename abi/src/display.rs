//! What the display driver, the display service and its clients say.
//!
//! A picture is shared memory that holds one 32-bit pixel, `0x00RRGGBB`, after
//! the other, row by row, without gaps.

use super::MAX_NAME;
use super::devices::KeyEvent;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

fn number(bytes: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*bytes)
}

impl Rect {
    pub const fn of_size(width: u32, height: u32) -> Self {
        Self {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    pub const fn is_empty(&self) -> bool {
        self.width == 0 || self.height == 0
    }

    /// Whether it lies in an area of this size. Nothing overflows, whatever the
    /// numbers are.
    pub fn is_inside(&self, width: u32, height: u32) -> bool {
        let fits = |start: u32, size: u32, limit: u32| {
            start.checked_add(size).is_some_and(|end| end <= limit)
        };
        fits(self.x, self.width, width) && fits(self.y, self.height, height)
    }

    /// The part that both have. They must be inside some area.
    pub fn intersection(&self, other: &Self) -> Option<Self> {
        let (x, y) = (self.x.max(other.x), self.y.max(other.y));
        let right = (self.x + self.width).min(other.x + other.width);
        let bottom = (self.y + self.height).min(other.y + other.height);
        (x < right && y < bottom).then(|| Self {
            x,
            y,
            width: right - x,
            height: bottom - y,
        })
    }

    /// The smallest that holds both. They must be inside some area.
    pub fn union(&self, other: &Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        Self {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }

    /// This size in the middle of an area, which must be at least as large.
    pub fn centred_in(&self, width: u32, height: u32) -> Self {
        Self {
            x: (width - self.width) / 2,
            y: (height - self.height) / 2,
            ..*self
        }
    }

    fn encode(&self) -> [u8; 16] {
        let mut bytes = [0; 16];
        let numbers = [self.x, self.y, self.width, self.height];
        for (chunk, number) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(numbers) {
            *chunk = number.to_le_bytes();
        }
        bytes
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let (numbers, []) = bytes.as_chunks::<4>() else {
            return None;
        };
        let [x, y, width, height] = numbers else {
            return None;
        };
        Some(Self {
            x: number(x),
            y: number(y),
            width: number(width),
            height: number(height),
        })
    }
}

/// The longest request.
pub const MAX_REQUEST: usize = 17;

/// Asks for a new channel to the display service, with the right to one picture.
/// Only for the channel that the service starts with. The answer carries the new
/// channel.
///
/// So a program cannot choose its own title, or make itself the background.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connect<'a> {
    Window {
        /// Printable ASCII, and at most [`super::MAX_NAME`] characters.
        title: &'a [u8],
        /// Whether a person can close the window with the mouse.
        can_close: bool,
    },
    /// Behind all windows, without a frame, and as large as the screen. Never
    /// hears of keys. There is only one at a time.
    Background,
}

impl<'a> Connect<'a> {
    const WINDOW: u8 = 9;
    const BACKGROUND: u8 = 10;

    /// Cuts off a title that is too long.
    pub fn encode(self, buffer: &mut [u8; 2 + MAX_NAME]) -> &[u8] {
        let Self::Window { title, can_close } = self else {
            buffer[0] = Self::BACKGROUND;
            return &buffer[..1];
        };
        let length = title.len().min(MAX_NAME);
        buffer[..2].copy_from_slice(&[Self::WINDOW, can_close as u8]);
        buffer[2..2 + length].copy_from_slice(&title[..length]);
        &buffer[..2 + length]
    }

    pub fn decode(message: &'a [u8]) -> Option<Self> {
        let (can_close, title) = match message {
            [Self::BACKGROUND] => return Some(Self::Background),
            [Self::WINDOW, can_close @ 0..=1, title @ ..] => (can_close, title),
            _ => return None,
        };
        let is_good = (1..=MAX_NAME).contains(&title.len())
            && title.iter().all(|byte| matches!(byte, b' '..=b'~'));
        is_good.then_some(Self::Window {
            title,
            can_close: *can_close == 1,
        })
    }
}

/// Sent by the display service to the driver, and by clients to the service.
/// Each gets one answer, which starts with zero or a [`DisplayError`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayRequest {
    /// Answered with the width and height of the screen, or by the service with
    /// those of the largest picture that fits into a window. The background's
    /// picture must have exactly the size that it is told.
    Size,
    /// Comes with a handle to shared memory that holds a picture of this size,
    /// which replaces the previous one. A client's appears at once. The driver's
    /// must be as large as the screen, and appears with [`Self::Show`].
    Picture { width: u32, height: u32 },
    /// This part of the picture has changed. Answered once it is on the screen.
    Show(Rect),
    /// Takes the picture off the screen. The driver keeps it for the next
    /// [`Self::Show`], and the service forgets it.
    Hide,
    /// Only for the service. The answer carries a channel for the mouse and the
    /// keyboard: each empty message on it is answered with the next [`Event`],
    /// once there is one. It replaces the previous channel.
    Events,
}

impl DisplayRequest {
    pub fn encode(self, buffer: &mut [u8; MAX_REQUEST]) -> &[u8] {
        let (kind, rect, length) = match self {
            Self::Size => (0, Rect::of_size(0, 0), 1),
            Self::Picture { width, height } => (1, Rect::of_size(width, height), 17),
            Self::Show(rect) => (2, rect, 17),
            Self::Hide => (3, Rect::of_size(0, 0), 1),
            Self::Events => (4, Rect::of_size(0, 0), 1),
        };
        buffer[0] = kind;
        buffer[1..].copy_from_slice(&rect.encode());
        &buffer[..length]
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        let (kind, rest) = message.split_first()?;
        match (kind, rest) {
            (0, []) => Some(Self::Size),
            (1, rest) => match Rect::decode(rest)? {
                Rect {
                    x: 0,
                    y: 0,
                    width,
                    height,
                } => Some(Self::Picture { width, height }),
                _ => None,
            },
            (2, rest) => Rect::decode(rest).map(Self::Show),
            (3, []) => Some(Self::Hide),
            (4, []) => Some(Self::Events),
            _ => None,
        }
    }
}

pub const SIZE_ANSWER: usize = 9;

/// The successful answer to [`DisplayRequest::Size`].
pub fn encode_size(width: u32, height: u32) -> [u8; SIZE_ANSWER] {
    let mut answer = [0; SIZE_ANSWER];
    answer[1..5].copy_from_slice(&width.to_le_bytes());
    answer[5..].copy_from_slice(&height.to_le_bytes());
    answer
}

/// The same, without the zero that it starts with.
pub fn decode_size(answer: &[u8]) -> Option<(u32, u32)> {
    match answer.as_chunks::<4>() {
        ([width, height], []) => Some((number(width), number(height))),
        _ => None,
    }
}

/// What a window hears of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Pointer(PointerEvent),
    /// Only while the window is in front.
    Key(KeyEvent),
    /// Whether the window is now in front. If not, it does not hear of keys that
    /// are released.
    Focus(bool),
}

pub const MAX_EVENT: usize = 11;

impl Event {
    pub fn encode(self, buffer: &mut [u8; MAX_EVENT]) -> &[u8] {
        let length = match self {
            Self::Pointer(event) => {
                buffer[1..].copy_from_slice(&event.encode());
                buffer[0] = 0;
                MAX_EVENT
            }
            Self::Key(event) => {
                buffer[1..4].copy_from_slice(&event.encode());
                buffer[0] = 1;
                4
            }
            Self::Focus(is_front) => {
                buffer[..2].copy_from_slice(&[2, is_front as u8]);
                2
            }
        };
        &buffer[..length]
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        match message {
            [0, rest @ ..] => PointerEvent::decode(rest).map(Self::Pointer),
            [1, rest @ ..] => KeyEvent::decode(rest).map(Self::Key),
            [2, is_front @ 0..=1] => Some(Self::Focus(*is_front == 1)),
            _ => None,
        }
    }
}

/// Where the mouse pointer is, for the program whose picture it is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PointerEvent {
    /// Whether it belongs to the picture. If not, everything else is zero, and
    /// nothing follows until it comes back.
    pub present: bool,
    /// See [`super::devices::buttons`].
    pub buttons: u8,
    /// From the left edge of the picture. Outside it while a button is held.
    pub x: i32,
    /// From the top edge.
    pub y: i32,
}

impl PointerEvent {
    pub fn encode(self) -> [u8; 10] {
        let mut message = [0; 10];
        message[0] = self.present as u8;
        message[1] = self.buttons;
        message[2..6].copy_from_slice(&self.x.to_le_bytes());
        message[6..].copy_from_slice(&self.y.to_le_bytes());
        message
    }

    pub fn decode(message: &[u8]) -> Option<Self> {
        let [present @ 0..=1, buttons, place @ ..] = message else {
            return None;
        };
        let ([x, y], []) = place.as_chunks::<4>() else {
            return None;
        };
        Some(Self {
            present: *present == 1,
            buttons: *buttons,
            x: i32::from_le_bytes(*x),
            y: i32::from_le_bytes(*y),
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum DisplayError {
    /// Not a request, or one that does not suit the picture or the screen.
    BadRequest = 1,
    /// Too many clients.
    TooMany = 2,
    /// Never sent: there is no display, or it broke the rules.
    NoAnswer = 3,
}

impl DisplayError {
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::BadRequest,
            2 => Self::TooMany,
            _ => Self::NoAnswer,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn requests_round_trip_and_bad_ones_are_refused() {
        let requests = [
            DisplayRequest::Size,
            DisplayRequest::Picture {
                width: 640,
                height: u32::MAX,
            },
            DisplayRequest::Show(rect(1, 2, 3, u32::MAX)),
            DisplayRequest::Hide,
            DisplayRequest::Events,
        ];
        for request in requests {
            let mut buffer = [0; MAX_REQUEST];
            let message = request.encode(&mut buffer);
            assert_eq!(DisplayRequest::decode(message), Some(request));
            for length in 0..message.len() {
                assert_eq!(DisplayRequest::decode(&message[..length]), None);
            }
            let longer = [message, &[0]].concat();
            assert_eq!(DisplayRequest::decode(&longer), None);
        }
        let mut moved = [1; MAX_REQUEST];
        assert_eq!(DisplayRequest::decode(&moved), None);
        moved[0] = 5;
        assert_eq!(DisplayRequest::decode(&moved), None);
        assert_eq!(DisplayRequest::decode(&[9]), None);
        assert_eq!(decode_size(&encode_size(1280, 800)[1..]), Some((1280, 800)));
        assert_eq!(decode_size(&[0; 7]), None);
    }

    #[test]
    fn connections_need_a_title_that_can_be_read() {
        let connect = Connect::Window {
            title: b"a name",
            can_close: true,
        };
        let mut buffer = [0; 2 + MAX_NAME];
        assert_eq!(Connect::decode(connect.encode(&mut buffer)), Some(connect));
        let long = Connect::Window {
            title: &[b'x'; 99],
            can_close: false,
        };
        let cut = Connect::Window {
            title: &[b'x'; MAX_NAME],
            can_close: false,
        };
        assert_eq!(Connect::decode(long.encode(&mut buffer)), Some(cut));
        let background = Connect::Background;
        let message = background.encode(&mut buffer);
        assert_eq!(Connect::decode(message), Some(background));
        for bad in [
            &b"\x09\x01"[..],
            b"\x09\x02a",
            b"\x09\x00a\n",
            b"\x08\x00a",
            b"\x0A\x00",
            b"",
        ] {
            assert_eq!(Connect::decode(bad), None);
        }
        let too_long = [&[9, 0][..], &[b'a'; MAX_NAME + 1]].concat();
        assert_eq!(Connect::decode(&too_long), None);
    }

    #[test]
    fn events_round_trip() {
        let key = KeyEvent {
            code: 0x1E,
            extended: false,
            pressed: true,
            character: b'a',
        };
        for event in [
            Event::Pointer(PointerEvent::default()),
            Event::Key(key),
            Event::Focus(true),
        ] {
            let mut buffer = [0; MAX_EVENT];
            let message = event.encode(&mut buffer);
            assert_eq!(Event::decode(message), Some(event));
            assert_eq!(Event::decode(&message[..message.len() - 1]), None);
        }
        assert_eq!(Event::decode(&[3, 0]), None);
        assert_eq!(Event::decode(&[2, 2]), None);
    }

    #[test]
    fn pointer_events_round_trip() {
        let event = PointerEvent {
            present: true,
            buttons: 5,
            x: -3,
            y: 1 << 20,
        };
        let message = event.encode();
        assert_eq!(PointerEvent::decode(&message), Some(event));
        assert_eq!(PointerEvent::decode(&message[..9]), None);
        assert_eq!(PointerEvent::decode(&[2; 10]), None);
    }

    #[test]
    fn nothing_outside_counts_as_inside() {
        assert!(rect(0, 0, 10, 5).is_inside(10, 5));
        assert!(rect(9, 4, 1, 1).is_inside(10, 5));
        for bad in [
            rect(0, 0, 11, 5),
            rect(1, 0, 10, 5),
            rect(0, 5, 1, 1),
            rect(u32::MAX, 0, 1, 1),
            rect(1, 0, u32::MAX, 1),
            rect(0, u32::MAX, 1, u32::MAX),
        ] {
            assert!(!bad.is_inside(10, 5), "{bad:?}");
        }
        assert!(!rect(u32::MAX, 0, 1, 1).is_inside(u32::MAX, 5));
    }

    #[test]
    fn intersections_match_counting_pixels() {
        let has = |r: &Rect, x, y| {
            (r.x..r.x + r.width).contains(&x) && (r.y..r.y + r.height).contains(&y)
        };
        let some = || (0..5).flat_map(|x| (0..4).map(move |w| rect(x, 4 - x, w, 3)));
        for a in some() {
            for b in some() {
                let both = a.intersection(&b);
                let all = a.union(&b);
                let holds = |r: &Rect| r.is_empty() || r.intersection(&all) == Some(*r);
                assert!(holds(&a) && holds(&b));
                assert!([a.x, b.x].contains(&all.x) && [a.y, b.y].contains(&all.y));
                for (x, y) in (0..9).flat_map(|x| (0..9).map(move |y| (x, y))) {
                    let expected = has(&a, x, y) && has(&b, x, y);
                    assert_eq!(both.is_some_and(|r| has(&r, x, y)), expected);
                }
            }
        }
    }

    #[test]
    fn centred_pictures_stay_inside() {
        let picture = Rect::of_size(3, 10).centred_in(10, 10);
        assert_eq!(picture, rect(3, 0, 3, 10));
    }
}
