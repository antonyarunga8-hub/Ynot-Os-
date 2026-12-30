//! Names of programs and threads. Restricted to characters that are safe to
//! print, because some come from programs.

use core::fmt;
use ynot_abi::MAX_NAME;

/// 1 to 16 lower-case letters, digits and hyphens.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    bytes: [u8; MAX_NAME],
    length: usize,
}

impl Name {
    pub fn new(name: &[u8]) -> Option<Self> {
        let valid = |b: &u8| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-';
        if name.is_empty() || !name.iter().all(valid) {
            return None;
        }
        let mut bytes = [0; MAX_NAME];
        bytes.get_mut(..name.len())?.copy_from_slice(name);
        Some(Self {
            bytes,
            length: name.len(),
        })
    }

    pub fn as_str(&self) -> &str {
        // Always ASCII, so the fallback is never used.
        core::str::from_utf8(&self.bytes[..self.length]).unwrap_or("?")
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_printable_names_that_fit() {
        for good in ["a", "echo-2", "sixteen-letters-"] {
            assert_eq!(Name::new(good.as_bytes()).unwrap().to_string(), good);
        }
        for bad in ["", "A", "a b", "a\n", "a\0", "\u{e9}", "seventeen-letters"] {
            assert_eq!(Name::new(bad.as_bytes()), None, "{bad:?}");
        }
    }
}
