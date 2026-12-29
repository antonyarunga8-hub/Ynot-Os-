//! Kernel command line: whitespace-separated `key=value` pairs or bare flags.

#[derive(Clone, Copy, Debug, Default)]
pub struct CommandLine<'a>(&'a str);

impl<'a> CommandLine<'a> {
    pub fn new(text: &'a str) -> Self {
        Self(text.trim())
    }

    pub fn as_str(&self) -> &'a str {
        self.0
    }

    /// The value of the last `key=value` entry for `key`.
    pub fn get(&self, key: &str) -> Option<&'a str> {
        self.0
            .split_whitespace()
            .rev()
            .filter_map(|word| word.split_once('='))
            .find(|(k, _)| *k == key)
            .map(|(_, value)| value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_values_and_prefers_the_last() {
        let line = CommandLine::new("  exit=qemu quiet\n a=1 a=2 b=x=y ");
        assert_eq!(line.get("exit"), Some("qemu"));
        assert_eq!(line.get("a"), Some("2"));
        assert_eq!(line.get("b"), Some("x=y"));
        assert_eq!(line.get("quiet"), None);
        assert_eq!(line.get("exi"), None);
        assert_eq!(CommandLine::new("").get("a"), None);
    }
}
