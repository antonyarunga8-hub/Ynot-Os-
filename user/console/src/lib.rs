//! What the console does with keys and lines, apart from the screen and the
//! programs it runs. `user/programs/src/bin/console.rs` does the rest.
#![cfg_attr(not(test), no_std)]
#![forbid(unsafe_code)]

use core::net::Ipv4Addr;
use ynot_abi::devices::KeyEvent;

pub const MAX_LINE: usize = 120;

const CONTROL: u8 = 0x1D;
const C: u8 = 0x2E;
const BACKSPACE: u8 = 0x08;

/// What a key did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// This character was added at the end.
    Added(u8),
    /// The last character was removed.
    Erased,
    /// The line is complete.
    Submitted,
    /// Ctrl+C.
    Interrupted,
}

#[derive(Debug)]
pub struct LineEditor {
    text: [u8; MAX_LINE],
    length: usize,
    /// Left and right.
    control: [bool; 2],
}

impl LineEditor {
    pub const fn new() -> Self {
        Self {
            text: [0; MAX_LINE],
            length: 0,
            control: [false; 2],
        }
    }

    pub fn line(&self) -> &[u8] {
        &self.text[..self.length]
    }

    pub fn clear(&mut self) {
        self.length = 0;
    }

    /// Keys that are released from now on are not reported here.
    pub fn let_go(&mut self) {
        self.control = [false; 2];
    }

    pub fn feed(&mut self, key: KeyEvent) -> Action {
        if key.code == CONTROL {
            self.control[key.extended as usize] = key.pressed;
        }
        if !key.pressed {
            return Action::Nothing;
        }
        if self.control.contains(&true) {
            return match key.code {
                C => Action::Interrupted,
                _ => Action::Nothing,
            };
        }
        match key.character {
            b'\n' => Action::Submitted,
            BACKSPACE if self.length > 0 => {
                self.length -= 1;
                Action::Erased
            }
            character @ b' '..=b'~' if self.length < MAX_LINE => {
                self.text[self.length] = character;
                self.length += 1;
                Action::Added(character)
            }
            _ => Action::Nothing,
        }
    }
}

impl Default for LineEditor {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command<'a> {
    Empty,
    Help,
    /// The empty path is the root.
    List(&'a str),
    Show(&'a str),
    Run(&'a str),
    /// Starts a program that may show a window, without waiting for it.
    Draw(&'a str),
    /// Ends a program that `Draw` started.
    Stop(&'a str),
    /// Lists those programs.
    Programs,
    Network,
    Ping(Ipv4Addr),
    Clear,
    Exit,
    /// Not a command.
    Unknown(&'a str),
    /// A command that was used wrongly, and how to use it.
    Usage(&'static str),
}

/// Paths start at the root with or without a slash, and may end with one.
fn path(text: &str) -> &str {
    let text = text.strip_prefix('/').unwrap_or(text);
    text.strip_suffix('/').unwrap_or(text)
}

impl<'a> Command<'a> {
    /// Everything after the command is one argument, so names can hold spaces.
    pub fn parse(line: &'a [u8]) -> Self {
        // The editor accepts only ASCII.
        let line = core::str::from_utf8(line).unwrap_or("").trim();
        let (command, argument) = line.split_once(' ').unwrap_or((line, ""));
        let argument = argument.trim();
        match (command, argument.is_empty()) {
            ("", _) => Self::Empty,
            ("help", true) => Self::Help,
            ("list", _) => Self::List(path(argument)),
            ("show", false) => Self::Show(path(argument)),
            ("run", false) => Self::Run(argument),
            ("draw", false) => Self::Draw(argument),
            ("stop", false) => Self::Stop(argument),
            ("programs", true) => Self::Programs,
            ("network", true) => Self::Network,
            ("ping", _) => match argument.parse() {
                Ok(address) => Self::Ping(address),
                Err(_) => Self::Usage("ping ADDRESS, such as ping 10.0.2.2"),
            },
            ("clear", true) => Self::Clear,
            ("exit", true) => Self::Exit,
            ("show", true) => Self::Usage("show FILE"),
            ("run", true) => Self::Usage("run PROGRAM"),
            ("help", false) => Self::Usage("help"),
            ("draw", true) => Self::Usage("draw PROGRAM"),
            ("stop", true) => Self::Usage("stop PROGRAM"),
            ("programs", false) => Self::Usage("programs"),
            ("network", false) => Self::Usage("network"),
            ("clear", false) => Self::Usage("clear"),
            ("exit", false) => Self::Usage("exit"),
            _ => Self::Unknown(command),
        }
    }
}

/// Text from a file or a program with everything replaced that could move
/// around the screen. New lines stay, and a tab becomes a space.
pub fn make_safe(text: &mut [u8]) {
    for byte in text {
        *byte = match *byte {
            b' '..=b'~' | b'\n' => *byte,
            b'\t' => b' ',
            _ => b'?',
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: u8, character: u8, pressed: bool) -> KeyEvent {
        KeyEvent {
            code,
            extended: false,
            pressed,
            character,
        }
    }

    fn type_text(editor: &mut LineEditor, text: &str) -> Vec<Action> {
        let keys = text.bytes().map(|b| key(0x10, b, true));
        keys.map(|k| editor.feed(k)).collect()
    }

    #[test]
    fn edits_a_line() {
        use Action::*;
        let mut e = LineEditor::new();
        let actions = type_text(&mut e, "\x08ab\x08c\n");
        assert_eq!(
            actions,
            [
                Nothing,
                Added(b'a'),
                Added(b'b'),
                Erased,
                Added(b'c'),
                Submitted
            ]
        );
        assert_eq!(e.line(), b"ac");
        e.clear();
        assert_eq!(e.line(), b"");
        // Releases, tabs and keys without a character change nothing.
        assert_eq!(e.feed(key(0x10, b'a', false)), Nothing);
        assert_eq!(type_text(&mut e, "\t\0"), [Nothing; 2]);
    }

    #[test]
    fn a_full_line_accepts_no_more() {
        let mut e = LineEditor::new();
        type_text(&mut e, &"x".repeat(MAX_LINE));
        assert_eq!(type_text(&mut e, "y"), [Action::Nothing]);
        assert_eq!(e.line(), [b'x'; MAX_LINE]);
        assert_eq!(
            type_text(&mut e, "\x08y\n")[1..],
            [Action::Added(b'y'), Action::Submitted]
        );
    }

    #[test]
    fn control_c_interrupts_with_either_key() {
        let c = key(C, b'c', true);
        for extended in [false, true] {
            let mut e = LineEditor::new();
            let control = |pressed| KeyEvent {
                extended,
                ..key(CONTROL, 0, pressed)
            };
            assert_eq!(e.feed(c), Action::Added(b'c'));
            assert_eq!(e.feed(control(true)), Action::Nothing);
            assert_eq!(e.feed(c), Action::Interrupted);
            // No other combination types anything.
            assert_eq!(e.feed(key(0x1E, b'a', true)), Action::Nothing);
            assert_eq!(e.feed(control(false)), Action::Nothing);
            assert_eq!(e.feed(c), Action::Added(b'c'));
        }
    }

    #[test]
    fn understands_commands() {
        use Command::*;
        for (line, expected) in [
            ("", Empty),
            ("   ", Empty),
            ("help", Help),
            ("list", List("")),
            ("list /", List("")),
            ("  list  about/ ", List("about")),
            ("show /about/version.txt", Show("about/version.txt")),
            ("show a file", Show("a file")),
            ("show", Usage("show FILE")),
            ("run echo", Run("echo")),
            ("run", Usage("run PROGRAM")),
            ("draw mandelbrot", Draw("mandelbrot")),
            ("draw", Usage("draw PROGRAM")),
            ("stop paint", Stop("paint")),
            ("stop", Usage("stop PROGRAM")),
            ("programs", Programs),
            ("programs x", Usage("programs")),
            ("exit now", Usage("exit")),
            ("network", Network),
            ("ping 10.0.2.2", Ping(Ipv4Addr::new(10, 0, 2, 2))),
            ("ping 10.0.2", Usage("ping ADDRESS, such as ping 10.0.2.2")),
            ("ping", Usage("ping ADDRESS, such as ping 10.0.2.2")),
            ("LIST", Unknown("LIST")),
            ("lists x", Unknown("lists")),
        ] {
            assert_eq!(Command::parse(line.as_bytes()), expected, "{line:?}");
        }
    }

    #[test]
    fn text_cannot_move_around_the_screen() {
        let mut text = *b"a\x08\x0c\x1b[2J\r\t\n\xff~";
        make_safe(&mut text);
        assert_eq!(&text, b"a???[2J? \n?~");
    }
}
