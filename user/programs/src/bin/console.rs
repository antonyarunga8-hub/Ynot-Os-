//! The console: shows files, and runs and stops programs, as a person types.
//!
//! `init` sends it six handles, in the order that [`Console::start`] expects.
//! A program that it runs gets one channel: every typed line is a message to the
//! program, and every message from the program is a line of output.
#![no_std]
#![no_main]

use core::net::Ipv4Addr;
use core::ptr::addr_of_mut;
use ynot_console::{Action, Command, LineEditor, MAX_LINE, make_safe};
use ynot_user::abi::devices::screen;
use ynot_user::abi::display::DisplayError;
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::network::NetworkError;
use ynot_user::abi::{Error, ExitStatus, MAX_MESSAGE};
use ynot_user::devices::read_key;
use ynot_user::display::connect;
use ynot_user::files::{LoadError, entry, load_program, open, read};
use ynot_user::network;
use ynot_user::{
    Handle, Line, channel, close, poll, poll_for, print, receive, receive_handle, send,
    send_handle, stop, try_send, wait,
};

ynot_user::program!(main);

const PROMPT: &[u8] = b"> ";
const PINGS: usize = 3;
const CURSOR: &[u8] = b"_";

const HELP: &[u8] = b"list [DIRECTORY]   show what is in a directory
show FILE          show a file
run PROGRAM        run a program from programs/
draw PROGRAM       run a program that may show a picture
network            show the address of this machine
ping ADDRESS       ask another machine whether it is there
clear              clear the screen
exit               end the console
Ctrl+C             stop the program that is running
";

/// Holds a program file while it is loaded. Too large for the stack.
static mut PROGRAM: [u8; 256 << 10] = [0; 256 << 10];

/// The screen or the keyboard is gone, so the console cannot go on.
struct Gone;

struct Console {
    launcher: Handle,
    keyboard: Handle,
    screen: Handle,
    root: Handle,
    network: Handle,
    display: Handle,
    editor: LineEditor,
    program: &'static mut [u8],
}

fn main(first: Option<Handle>) -> u32 {
    let Some(mut console) = first.and_then(Console::start) else {
        return 1;
    };
    match console.run() {
        Ok(()) => 0,
        Err(Gone) => {
            print!("there is no screen or no keyboard");
            2
        }
    }
}

fn describe(error: FileError) -> &'static str {
    match error {
        FileError::NotFound => "there is nothing with that name",
        FileError::WrongKind => "part of that path is not a directory",
        FileError::BadRequest => "that name is too long",
        FileError::Damaged => "the volume is damaged there",
        FileError::TooMany => "too many files are open",
        FileError::Unreadable | FileError::NotAVolume => "the disk cannot be read",
        FileError::NoAnswer => "the file service does not answer",
    }
}

fn describe_network(error: NetworkError) -> &'static str {
    match error {
        NetworkError::NotConnected => "this machine has no address yet",
        NetworkError::NoReply => "no reply",
        NetworkError::Unreachable => "there is no way to reach that address",
        NetworkError::NoAnswer => "there is no network",
        // Not possible for what the console asks.
        NetworkError::PortInUse | NetworkError::TooMany | NetworkError::BadRequest => {
            "the network service refused"
        }
    }
}

macro_rules! say {
    ($console:expr, $($argument:tt)*) => {
        $console.write(Line::new(format_args!($($argument)*)).as_bytes())
    };
}

impl Console {
    fn start(first: Handle) -> Option<Self> {
        let next = || receive_handle(first, &mut [0; 8]).ok()?.1;
        let (launcher, keyboard, screen) = (next()?, next()?, next()?);
        let (root, network, display) = (next()?, next()?, next()?);
        close(first).ok()?;
        Some(Self {
            launcher,
            keyboard,
            screen,
            root,
            network,
            display,
            editor: LineEditor::new(),
            // SAFETY: this program has one thread and runs this once, so there
            // is no other reference.
            program: unsafe { &mut *addr_of_mut!(PROGRAM) },
        })
    }

    fn write(&self, text: &[u8]) -> Result<(), Gone> {
        let mut parts = text.chunks(MAX_MESSAGE);
        parts.try_for_each(|part| send(self.screen, part).map_err(|_| Gone))
    }

    fn run(&mut self) -> Result<(), Gone> {
        self.write(&[screen::CLEAR])?;
        self.write(b"Ynot OS console. Type 'help' for the commands.\n")?;
        print!("ready");
        loop {
            let mut line = [0; MAX_LINE];
            let length = self.read_command(&mut line)?;
            match Command::parse(&line[..length]) {
                Command::Empty => {}
                Command::Help => self.write(HELP)?,
                Command::List(path) => self.list(path)?,
                Command::Show(path) => self.show(path)?,
                Command::Run(name) => self.run_program(name, None)?,
                Command::Draw(name) => match connect(self.display) {
                    Ok(display) => self.run_program(name, Some(display))?,
                    Err(DisplayError::TooMany) => self.write(b"too many pictures\n")?,
                    Err(_) => self.write(b"there is no display\n")?,
                },
                Command::Network => self.show_network()?,
                Command::Ping(address) => self.ping(address)?,
                Command::Clear => self.write(&[screen::CLEAR])?,
                Command::Exit => return Ok(()),
                Command::Unknown(name) => {
                    say!(self, "'{name}' is not a command. Type 'help'.\n")?;
                }
                Command::Usage(usage) => say!(self, "use it like this: {usage}\n")?,
            }
        }
    }

    /// Handles one key and shows what it did.
    fn next_key(&mut self) -> Result<Action, Gone> {
        let key = read_key(self.keyboard).map_err(|_| Gone)?;
        let action = self.editor.feed(key);
        match action {
            Action::Nothing => {}
            Action::Added(character) => self.write(&[screen::ERASE, character, CURSOR[0]])?,
            Action::Erased => self.write(&[screen::ERASE, screen::ERASE, CURSOR[0]])?,
            Action::Submitted => self.write(&[screen::ERASE, screen::NEW_LINE])?,
            Action::Interrupted => {
                self.write(&[screen::ERASE])?;
                self.write(b"^C\n")?;
            }
        }
        Ok(action)
    }

    /// Reads a line at the prompt, and returns its length.
    fn read_command(&mut self, line: &mut [u8; MAX_LINE]) -> Result<usize, Gone> {
        loop {
            self.editor.clear();
            self.write(PROMPT)?;
            self.write(CURSOR)?;
            loop {
                match self.next_key()? {
                    Action::Submitted => {
                        let text = self.editor.line();
                        line[..text.len()].copy_from_slice(text);
                        return Ok(text.len());
                    }
                    Action::Interrupted => break,
                    _ => {}
                }
            }
        }
    }

    /// Whether Ctrl+C was pressed. Drops everything else that was typed.
    fn interrupted(&mut self) -> Result<bool, Gone> {
        while poll_for(&[self.keyboard], 0).map_err(|_| Gone)? & 1 != 0 {
            let key = read_key(self.keyboard).map_err(|_| Gone)?;
            if self.editor.feed(key) == Action::Interrupted {
                self.write(b"^C\n")?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Opens a path, or says why not.
    fn open(&self, path: &str) -> Result<Option<Handle>, Gone> {
        match open(self.root, path) {
            Ok(node) => Ok(Some(node)),
            Err(error) => {
                say!(self, "{}\n", describe(error))?;
                Ok(None)
            }
        }
    }

    fn list(&mut self, path: &str) -> Result<(), Gone> {
        let Some(directory) = self.open(path)? else {
            return Ok(());
        };
        for index in 0.. {
            let mut name = [0; MAX_FILE_NAME];
            match entry(directory, index, &mut name) {
                Ok((info, name)) if info.kind == Kind::Directory => say!(self, "  {name}/\n")?,
                Ok((info, name)) => say!(self, "  {name:<24} {:>9} bytes\n", info.length)?,
                Err(FileError::NotFound) => break,
                Err(FileError::WrongKind) => {
                    self.write(b"that is a file, so use 'show'\n")?;
                    break;
                }
                Err(error) => {
                    say!(self, "{}\n", describe(error))?;
                    break;
                }
            }
            if self.interrupted()? {
                break;
            }
        }
        let _ = close(directory);
        Ok(())
    }

    fn show(&mut self, path: &str) -> Result<(), Gone> {
        let Some(file) = self.open(path)? else {
            return Ok(());
        };
        let mut offset = 0;
        let mut last = b'\n';
        loop {
            let mut buffer = [0; 1000];
            let length = match read(file, offset, &mut buffer) {
                Ok(length) => length,
                Err(FileError::WrongKind) => {
                    self.write(b"that is a directory, so use 'list'\n")?;
                    break;
                }
                Err(error) => {
                    say!(self, "{}\n", describe(error))?;
                    break;
                }
            };
            let text = &mut buffer[..length];
            make_safe(text);
            self.write(text)?;
            last = text.last().copied().unwrap_or(last);
            offset += length as u64;
            if length < buffer.len() || self.interrupted()? {
                break;
            }
        }
        if last != b'\n' {
            self.write(b"\n")?;
        }
        let _ = close(file);
        Ok(())
    }

    fn show_network(&self) -> Result<(), Gone> {
        let status = match network::status(self.network) {
            Ok(status) => status,
            Err(error) => return say!(self, "{}\n", describe_network(error)),
        };
        match status.address {
            Some(address) => say!(self, "address    {address}/{}\n", status.prefix)?,
            None => say!(self, "address    none yet\n")?,
        }
        if let Some(gateway) = status.gateway {
            say!(self, "gateway    {gateway}\n")?;
        }
        let [a, b, c, d, e, f] = status.hardware;
        say!(
            self,
            "hardware   {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}\n"
        )
    }

    fn ping(&mut self, address: Ipv4Addr) -> Result<(), Gone> {
        for _ in 0..PINGS {
            match network::ping(self.network, address) {
                // The clock has steps of ten.
                Ok(0) => say!(self, "{address} replied within 10 ms\n")?,
                Ok(time) => say!(self, "{address} replied after about {time} ms\n")?,
                Err(error) => {
                    say!(self, "{}\n", describe_network(error))?;
                    if error != NetworkError::NoReply {
                        break;
                    }
                }
            }
            if self.interrupted()? {
                break;
            }
        }
        Ok(())
    }

    /// `display` is the right to show a picture, if the program may.
    fn run_program(&mut self, name: &str, display: Option<Handle>) -> Result<(), Gone> {
        let path = Line::new(format_args!("programs/{name}"));
        let path = core::str::from_utf8(path.as_bytes()).unwrap_or("");
        let Ok((ours, theirs)) = channel() else {
            let _ = display.map(close);
            return say!(self, "there is no room for another program\n");
        };
        let loaded = load_program(self.launcher, self.root, path, name, self.program, theirs);
        match loaded {
            Ok(process) => {
                if let Some(display) = display
                    && send_handle(ours, b"", display).is_err()
                {
                    // It has ended already.
                    let _ = close(display);
                }
                say!(self, "running {name}, Ctrl+C stops it\n")?;
                self.attend(ours, process)?;
                let status = wait(process);
                let _ = close(process);
                match status {
                    Ok(ExitStatus::Exited(0)) => say!(self, "{name} ended\n")?,
                    Ok(ExitStatus::Exited(code)) => say!(self, "{name} ended with code {code}\n")?,
                    Ok(ExitStatus::Faulted(vector)) => {
                        say!(self, "{name} crashed (processor exception {vector})\n")?;
                    }
                    Ok(ExitStatus::Stopped) => say!(self, "{name} was stopped\n")?,
                    Err(error) => say!(self, "{name} was lost: {error:?}\n")?,
                }
            }
            Err(problem) => {
                let _ = close(theirs);
                let _ = display.map(close);
                match problem {
                    LoadError::TooLarge => self.write(b"that program is too large\n")?,
                    LoadError::File(FileError::WrongKind)
                    | LoadError::Kernel(Error::BadProgram) => {
                        self.write(b"that is not a program\n")?;
                    }
                    LoadError::File(error) => say!(self, "{}\n", describe(error))?,
                    LoadError::Kernel(error) => say!(self, "it did not start: {error:?}\n")?,
                }
            }
        }
        let _ = close(ours);
        Ok(())
    }

    /// Passes lines to and from a program until it has ended.
    fn attend(&mut self, channel: Handle, process: Handle) -> Result<(), Gone> {
        self.editor.clear();
        self.write(CURSOR)?;
        let mut open = true;
        loop {
            // A closed channel would always be ready, so it is left out.
            let handles = [self.keyboard, process, channel];
            let count = if open { 3 } else { 2 };
            let ready = poll(&handles[..count]).map_err(|_| Gone)?;
            if ready & 0b100 != 0 {
                open = self.show_output(channel)?;
            } else if ready & 0b010 != 0 {
                // It has ended, and everything it sent has been shown.
                return self.write(&[screen::ERASE; MAX_LINE + 1][..=self.editor.line().len()]);
            }
            // After every line of output, so that Ctrl+C always gets through.
            if ready & 0b001 == 0 {
                continue;
            }
            match self.next_key()? {
                Action::Submitted => {
                    let sent = try_send(channel, self.editor.line(), None);
                    self.editor.clear();
                    // If it has ended instead, the next round says so.
                    if sent == Err(Error::WouldWait) {
                        self.write(b"(it is not reading)\n")?;
                    }
                    self.write(CURSOR)?;
                }
                Action::Interrupted => {
                    self.editor.clear();
                    self.write(CURSOR)?;
                    let _ = stop(process);
                }
                _ => {}
            }
        }
    }

    /// Shows one line from a program above the one being typed. Returns whether
    /// there can be more.
    fn show_output(&mut self, channel: Handle) -> Result<bool, Gone> {
        let mut buffer = [0; MAX_MESSAGE];
        let Ok(message) = receive(channel, &mut buffer) else {
            return Ok(false);
        };
        let length = message.len();
        make_safe(&mut buffer[..length]);
        let typed = self.editor.line();
        self.write(&[screen::ERASE; MAX_LINE + 1][..=typed.len()])?;
        self.write(&buffer[..length])?;
        self.write(b"\n")?;
        self.write(typed)?;
        self.write(CURSOR)?;
        Ok(true)
    }
}
