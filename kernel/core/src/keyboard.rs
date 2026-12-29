//! Turns the byte stream of a PC keyboard ("scan code set 1") into key events.

use ynot_abi::devices::KeyEvent;

const RELEASED: u8 = 0x80;
const LEFT_SHIFT: u8 = 0x2A;
const RIGHT_SHIFT: u8 = 0x36;
const CAPS_LOCK: u8 = 0x3A;

/// US layout, by scan code from 0x02. Zero means that a key types nothing.
const PLAIN: &[u8; 56] = b"1234567890-=\x08\tqwertyuiop[]\n\0asdfghjkl;'`\0\\zxcvbnm,./\0*\0 ";
const SHIFTED: &[u8; 56] = b"!@#$%^&*()_+\x08\tQWERTYUIOP{}\n\0ASDFGHJKL:\"~\0|ZXCVBNM<>?\0*\0 ";

#[derive(Debug, Default)]
pub struct Decoder {
    extended: bool,
    /// Bytes of the Pause key still to be skipped.
    skip: u8,
    left_shift: bool,
    right_shift: bool,
    caps_lock: bool,
}

impl Decoder {
    pub fn feed(&mut self, byte: u8) -> Option<KeyEvent> {
        if self.skip > 0 {
            self.skip -= 1;
            return None;
        }
        match byte {
            0xE0 => {
                self.extended = true;
                return None;
            }
            // Pause is the only key with this prefix. It has no release.
            0xE1 => {
                self.skip = 2;
                return None;
            }
            // Overrun and error reports.
            0x00 | 0xFF => return None,
            _ => {}
        }
        let extended = core::mem::take(&mut self.extended);
        let (code, pressed) = (byte & !RELEASED, byte & RELEASED == 0);
        match code {
            // The keyboard adds these around some keys for very old software.
            LEFT_SHIFT | RIGHT_SHIFT if extended => return None,
            LEFT_SHIFT => self.left_shift = pressed,
            RIGHT_SHIFT => self.right_shift = pressed,
            CAPS_LOCK if pressed => self.caps_lock = !self.caps_lock,
            _ => {}
        }
        Some(KeyEvent {
            code,
            extended,
            pressed,
            character: self.character(code, extended),
        })
    }

    fn character(&self, code: u8, extended: bool) -> u8 {
        // Of the extended keys, only the keypad's Enter and slash type anything.
        if extended {
            return match code {
                0x1C => b'\n',
                0x35 => b'/',
                _ => 0,
            };
        }
        let Some(index) = (code as usize).checked_sub(2) else {
            return 0;
        };
        let plain = PLAIN.get(index).copied().unwrap_or(0);
        let shift = self.left_shift || self.right_shift;
        // Caps Lock affects letters only.
        if shift != (self.caps_lock && plain.is_ascii_lowercase()) {
            SHIFTED.get(index).copied().unwrap_or(0)
        } else {
            plain
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn typed(bytes: &[u8]) -> String {
        let mut decoder = Decoder::default();
        let events = bytes.iter().filter_map(|b| decoder.feed(*b));
        let pressed = events.filter(|e| e.pressed && e.character != 0);
        pressed.map(|e| e.character as char).collect()
    }

    #[test]
    fn types_every_row_of_the_keyboard() {
        let keys: Vec<u8> = (0x02..=0x39).collect();
        assert_eq!(
            typed(&keys[..0x28]),
            "1234567890-=\u{8}\tqwertyuiop[]\nasdfghjkl;'`"
        );
        assert_eq!(typed(&[0x2B, 0x2C, 0x32, 0x35, 0x39]), "\\zm/ ");
    }

    #[test]
    fn shift_and_caps_lock_combine() {
        // a, A with left shift, a, A with right shift
        let shifts = [0x1E, 0x2A, 0x1E, 0xAA, 0x1E, 0x36, 0x1E, 0xB6];
        assert_eq!(typed(&shifts), "aAaA");
        // Caps Lock on: A and 1, then with shift a and !, then off again.
        let caps = [
            0x3A, 0xBA, 0x1E, 0x02, 0x2A, 0x1E, 0x02, 0xAA, 0x3A, 0xBA, 0x1E,
        ];
        assert_eq!(typed(&caps), "A1a!a");
        // Letting go of one shift key while holding the other.
        assert_eq!(typed(&[0x2A, 0x36, 0xAA, 0x1E]), "A");
    }

    #[test]
    fn extended_keys_differ_from_their_twins() {
        let mut decoder = Decoder::default();
        // Up arrow shares its code with keypad 8.
        assert_eq!(decoder.feed(0xE0), None);
        let up = decoder.feed(0x48).unwrap();
        assert_eq!((up.code, up.extended, up.pressed), (0x48, true, true));
        assert_eq!(decoder.feed(0xE0), None);
        assert!(!decoder.feed(0xC8).unwrap().pressed);
        assert!(!decoder.feed(0x48).unwrap().extended);
        assert_eq!(typed(&[0xE0, 0x1C, 0xE0, 0x35, 0xE0, 0x1E]), "\n/");
        // The imitation shift must not make the next key upper case.
        assert_eq!(typed(&[0xE0, 0x2A, 0x1E]), "a");
    }

    #[test]
    fn pause_and_errors_leave_no_trace() {
        assert_eq!(typed(&[0xE1, 0x1D, 0x45, 0xE1, 0x9D, 0xC5, 0x1E]), "a");
        assert_eq!(typed(&[0x00, 0xFF, 0x1E]), "a");
    }

    #[test]
    fn no_sequence_panics() {
        let mut decoder = Decoder::default();
        for first in 0..=255 {
            for second in 0..=255 {
                decoder.feed(first);
                decoder.feed(second);
            }
        }
    }
}
