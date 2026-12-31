//! Turns the byte stream of a PS/2 mouse into events, and keeps them until
//! someone reads them.

use ynot_abi::devices::{MouseEvent, buttons};

/// Always set in the first byte of three, and only by chance in the others.
const FIRST: u8 = 1 << 3;
const X_NEGATIVE: u8 = 1 << 4;
const Y_NEGATIVE: u8 = 1 << 5;
const X_OVERFLOW: u8 = 1 << 6;
const Y_OVERFLOW: u8 = 1 << 7;

#[derive(Debug)]
pub struct Decoder {
    packet: [u8; 3],
    length: usize,
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            packet: [0; 3],
            length: 0,
        }
    }

    pub fn feed(&mut self, byte: u8) -> Option<MouseEvent> {
        // After a lost byte, this finds the beginning again.
        if self.length == 0 && byte & FIRST == 0 {
            return None;
        }
        self.packet[self.length] = byte;
        self.length = (self.length + 1) % 3;
        if self.length != 0 {
            return None;
        }
        let [flags, x, y] = self.packet;
        let movement = |low: u8, negative: u8, overflow: u8| match flags & overflow {
            0 => low as i16 - if flags & negative != 0 { 256 } else { 0 },
            // The mouse moved too far to say how far.
            _ => 0,
        };
        Some(MouseEvent {
            x: movement(x, X_NEGATIVE, X_OVERFLOW),
            // A mouse counts upwards.
            y: -movement(y, Y_NEGATIVE, Y_OVERFLOW),
            buttons: flags & buttons::ALL,
        })
    }
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

pub const QUEUE: usize = 16;

/// Adds up movements that nobody has read yet. Keeps clicks, and where they
/// happened, unless there are too many. The sum of all movements and the last
/// state of the buttons are always right.
pub struct Queue {
    events: [MouseEvent; QUEUE],
    start: usize,
    length: usize,
    /// As of the last event.
    buttons: u8,
    /// Whether the last event was only a movement, so that more can be added.
    is_open: bool,
}

impl Queue {
    pub const fn new() -> Self {
        const NOTHING: MouseEvent = MouseEvent {
            x: 0,
            y: 0,
            buttons: 0,
        };
        Self {
            events: [NOTHING; QUEUE],
            start: 0,
            length: 0,
            buttons: 0,
            is_open: false,
        }
    }

    pub fn push(&mut self, event: MouseEvent) {
        let is_movement = event.buttons == self.buttons;
        if is_movement && (event.x, event.y) == (0, 0) {
            return;
        }
        self.buttons = event.buttons;
        let can_join = is_movement && self.is_open;
        if self.length > 0 && (can_join || self.length == QUEUE) {
            let last = &mut self.events[(self.start + self.length - 1) % QUEUE];
            last.x = last.x.saturating_add(event.x);
            last.y = last.y.saturating_add(event.y);
            last.buttons = event.buttons;
        } else {
            self.events[(self.start + self.length) % QUEUE] = event;
            self.length += 1;
            self.is_open = is_movement;
        }
    }

    pub fn pop(&mut self) -> Option<MouseEvent> {
        self.length = self.length.checked_sub(1)?;
        let event = self.events[self.start];
        self.start = (self.start + 1) % QUEUE;
        Some(event)
    }
}

impl Default for Queue {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(x: i16, y: i16, buttons: u8) -> MouseEvent {
        MouseEvent { x, y, buttons }
    }

    fn decode(bytes: &[u8]) -> Vec<MouseEvent> {
        let mut decoder = Decoder::new();
        bytes.iter().filter_map(|b| decoder.feed(*b)).collect()
    }

    fn drain(queue: &mut Queue) -> Vec<MouseEvent> {
        core::iter::from_fn(|| queue.pop()).collect()
    }

    #[test]
    fn decodes_directions_and_buttons() {
        assert_eq!(decode(&[0x08, 5, 7]), [event(5, -7, 0)]);
        assert_eq!(decode(&[0x39, 0xFB, 0xF9]), [event(-5, 7, 1)]);
        assert_eq!(decode(&[0x3E, 0, 0]), [event(-256, 256, 6)]);
        // Too far to the right, and a little up.
        assert_eq!(decode(&[0x48, 9, 2]), [event(0, -2, 0)]);
    }

    #[test]
    fn finds_its_place_after_a_lost_byte() {
        // The first byte of the first packet is missing.
        let events = decode(&[1, 1, 0x08, 2, 2, 0x09, 3, 3]);
        assert_eq!(events, [event(2, -2, 0), event(3, -3, 1)]);
    }

    #[test]
    fn movements_are_added_up_and_clicks_keep_their_place() {
        let mut queue = Queue::new();
        for step in [
            event(1, 1, 0),
            event(2, 3, 0),
            event(0, 0, 1),
            event(10, 0, 1),
            event(10, 0, 1),
            event(0, 0, 0),
            event(0, 0, 0),
            event(-5, 0, 0),
        ] {
            queue.push(step);
        }
        let expected = [
            event(3, 4, 0),
            event(0, 0, 1),
            event(20, 0, 1),
            event(0, 0, 0),
            event(-5, 0, 0),
        ];
        assert_eq!(drain(&mut queue), expected);
        // Nothing is added to an event that is already gone.
        queue.push(event(1, 0, 0));
        assert_eq!(drain(&mut queue), [event(1, 0, 0)]);
    }

    #[test]
    fn too_many_clicks_leave_the_right_state() {
        let mut queue = Queue::new();
        for step in 0..1001 {
            queue.push(event(2, -1, (step % 2) as u8));
        }
        queue.push(event(0, 0, 4));
        let events = drain(&mut queue);
        assert_eq!(events.len(), QUEUE);
        let sum = events.iter().fold((0, 0), |s, e| (s.0 + e.x, s.1 + e.y));
        assert_eq!(sum, (2002, -1001));
        assert_eq!(events.last().unwrap().buttons, 4);
        for _ in 0..1000 {
            queue.push(event(i16::MAX, i16::MIN, 4));
        }
        assert_eq!(drain(&mut queue), [event(i16::MAX, i16::MIN, 4)]);
    }

    #[test]
    fn no_bytes_panic() {
        let mut decoder = Decoder::new();
        let mut queue = Queue::new();
        let mut random = 1u32;
        for _ in 0..200_000 {
            random = random.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            if let Some(event) = decoder.feed((random >> 16) as u8) {
                assert!(event.buttons <= buttons::ALL);
                queue.push(event);
            }
        }
        assert_eq!(drain(&mut queue).len(), QUEUE);
    }
}
