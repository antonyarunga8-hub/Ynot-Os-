//! The console: shows files, and runs and stops programs, as a person types.
//!
//! It draws in a window. If there is no display service, it uses the text screen
//! and the keyboard instead.
//!
//! `init` sends it seven handles, in the order that [`Console::start`] expects.
//! A program that it runs gets one channel: every typed line is a message to the
//! program, and every message from the program is a line of output. Programs that
//! were started with `draw` run at the same time as the console, and get what is
//! typed in their own window instead. The desktop asks for such programs too: each
//! message from it is the name of one.
#![no_std]
#![no_main]

use core::net::Ipv4Addr;
use core::ptr::addr_of_mut;
use ynot_console::{Action, Command, LineEditor, MAX_LINE, make_safe};
use ynot_text::{Color, Surface};
use ynot_user::abi::devices::screen;
use ynot_user::abi::display::{DisplayError, Event, Rect};
use ynot_user::abi::files::{FileError, Kind, MAX_FILE_NAME};
use ynot_user::abi::network::NetworkError;
use ynot_user::abi::{Error, ExitStatus, MAX_MESSAGE, MAX_NAME, is_program_name};
use ynot_user::devices::read_key;
use ynot_user::display::{Events, Picture, connect, screen_size};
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
draw PROGRAM       start a program that has a window
programs           list the programs that draw started
stop PROGRAM       end one of them
network            show the address of this machine
ping ADDRESS       ask another machine whether it is there
clear              clear the screen
exit               end the console
Ctrl+C             stop the program that runs here
Alt+Tab            go to another window
";

/// Holds a program file while it is loaded. Too large for the stack.
static mut PROGRAM: [u8; 256 << 10] = [0; 256 << 10];

/// The screen or the keyboard is gone, so the console cannot go on.
struct Gone;

impl From<DisplayError> for Gone {
    fn from(_: DisplayError) -> Self {
        Self
    }
}

/// The largest window, in characters.
const COLUMNS: usize = 80;
const ROWS: usize = 30;

/// Where the text of the window is drawn.
struct Paper {
    picture: Picture,
    width: u32,
    height: u32,
    /// What has changed since it was last shown.
    changed: Option<Rect>,
}

impl Surface for Paper {
    fn width(&self) -> usize {
        self.width as usize
    }

    fn height(&self) -> usize {
        self.height as usize
    }

    fn fill(&mut self, x: usize, y: usize, width: usize, height: usize, color: Color) {
        let part = Rect {
            x: x as u32,
            y: y as u32,
            width: width as u32,
            height: height as u32,
        };
        let Some(part) = part.intersection(&Rect::of_size(self.width, self.height)) else {
            return;
        };
        let color = u32::from_be_bytes([0, color.r, color.g, color.b]);
        self.picture.fill(part, color);
        self.changed = Some(self.changed.map_or(part, |changed| changed.union(&part)));
    }
}

type Text = ynot_text::Console<Paper, COLUMNS, ROWS>;

struct Window {
    text: Text,
    /// Always asked for the next event.
    events: Events,
    /// Lines since the window was last shown.
    unseen: u32,
}

/// Where the text goes, and the keys come from.
#[expect(clippy::large_enum_variant, reason = "there is one, and no heap")]
enum Terminal {
    Window(Window),
    Devices { screen: Handle, keyboard: Handle },
}

impl Window {
    fn open(display: Handle) -> Result<Self, DisplayError> {
        let (width, height) = screen_size(display)?;
        let scale = ynot_text::scale_for(width as usize);
        let fit = |count: usize, cell: usize, limit: u32| {
            let size = count * cell * scale + 2 * ynot_text::MARGIN;
            (size as u32).min(limit)
        };
        let width = fit(COLUMNS, ynot_text::CELL_WIDTH, width);
        let height = fit(ROWS, ynot_text::CELL_HEIGHT, height);
        let paper = Paper {
            picture: Picture::new(display, width, height)?,
            width,
            height,
            changed: None,
        };
        let text = Text::new(paper, scale).ok_or(DisplayError::BadRequest)?;
        let events = Events::new(display)?;
        events.ask()?;
        Ok(Self {
            text,
            events,
            unseen: 0,
        })
    }

    fn show(&mut self) -> Result<(), DisplayError> {
        self.unseen = 0;
        let paper = self.text.surface();
        match paper.changed.take() {
            Some(part) => paper.picture.show(part),
            None => Ok(()),
        }
    }
}

impl Terminal {
    fn open(display: Handle, screen: Handle, keyboard: Handle) -> Self {
        // Without a cross, because closing it would end the session.
        let window = connect(display, "console", false).and_then(Window::open);
        match window {
            Ok(window) => {
                let _ = (close(screen), close(keyboard));
                Self::Window(window)
            }
            Err(_) => Self::Devices { screen, keyboard },
        }
    }

    fn write(&mut self, text: &[u8]) -> Result<(), Gone> {
        match self {
            Self::Window(window) => {
                window.text.write_text(text);
                // Drawing is slow, so it waits until there is nothing to do, but
                // not for ever.
                window.unseen += 1;
                if window.unseen > 100 {
                    window.show()?;
                }
                Ok(())
            }
            Self::Devices { screen, .. } => {
                let mut parts = text.chunks(MAX_MESSAGE);
                parts.try_for_each(|part| send(*screen, part).map_err(|_| Gone))
            }
        }
    }

    fn show(&mut self) -> Result<(), Gone> {
        match self {
            Self::Window(window) => Ok(window.show()?),
            Self::Devices { .. } => Ok(()),
        }
    }

    /// Is ready to be received from when [`Self::read`] will not wait.
    fn input(&self) -> Handle {
        match self {
            Self::Window(window) => window.events.channel(),
            Self::Devices { keyboard, .. } => *keyboard,
        }
    }

    fn read(&self) -> Result<Event, Gone> {
        match self {
            Self::Window(window) => {
                let event = window.events.receive()?;
                window.events.ask()?;
                Ok(event)
            }
            Self::Devices { keyboard, .. } => read_key(*keyboard).map(Event::Key).map_err(|_| Gone),
        }
    }
}

/// A program that was started here and has not ended.
struct Job {
    name: [u8; MAX_NAME],
    name_length: usize,
    process: Handle,
    channel: Handle,
    /// Whether the program can still send something.
    is_open: bool,
}

impl Job {
    fn name(&self) -> &str {
        core::str::from_utf8(&self.name[..self.name_length]).unwrap_or("?")
    }
}

const MAX_JOBS: usize = 8;

/// What the console was waiting for.
enum Wake {
    Key(Action),
    /// The program that [`Console::attend`] is about has ended.
    Ended,
}

struct Console {
    launcher: Handle,
    terminal: Terminal,
    root: Handle,
    network: Handle,
    display: Handle,
    /// Asks for programs. `None` once it has gone.
    desktop: Option<Handle>,
    editor: LineEditor,
    /// What is in front of the line being typed.
    prompt: &'static [u8],
    jobs: [Option<Job>; MAX_JOBS],
    /// The program that gets the lines, instead of the console.
    front: Option<usize>,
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
        let desktop = Some(next()?);
        close(first).ok()?;
        Some(Self {
            launcher,
            terminal: Terminal::open(display, screen, keyboard),
            root,
            network,
            display,
            desktop,
            editor: LineEditor::new(),
            prompt: b"",
            jobs: [const { None }; MAX_JOBS],
            front: None,
            // SAFETY: this program has one thread and runs this once, so there
            // is no other reference.
            program: unsafe { &mut *addr_of_mut!(PROGRAM) },
        })
    }

    fn write(&mut self, text: &[u8]) -> Result<(), Gone> {
        self.terminal.write(text)
    }

    fn run(&mut self) -> Result<(), Gone> {
        self.write(&[screen::CLEAR])?;
        self.write(b"Ynot OS console. Type 'help' for the commands.\n")?;
        print!("ready");
        loop {
            let mut line = [0; MAX_LINE];
            let length = self.read_command(&mut line)?;
            self.terminal.show()?;
            match Command::parse(&line[..length]) {
                Command::Empty => {}
                Command::Help => self.write(HELP)?,
                Command::List(path) => self.list(path)?,
                Command::Show(path) => self.show(path)?,
                Command::Run(name) => {
                    if let Some(index) = self.start_program(name, None)? {
                        say!(self, "running {name}, Ctrl+C stops it\n")?;
                        self.attend(index)?;
                    }
                }
                Command::Draw(name) => self.draw(name)?,
                Command::Programs => self.list_programs()?,
                Command::Stop(name) => self.stop_program(name)?,
                Command::Network => self.show_network()?,
                Command::Ping(address) => self.ping(address)?,
                Command::Clear => self.write(&[screen::CLEAR])?,
                Command::Exit => return self.end_programs(),
                Command::Unknown(name) => {
                    say!(self, "'{name}' is not a command. Type 'help'.\n")?;
                }
                Command::Usage(usage) => say!(self, "use it like this: {usage}\n")?,
            }
        }
    }

    /// Starts a program that gets a window.
    fn draw(&mut self, name: &str) -> Result<(), Gone> {
        match connect(self.display, name, true) {
            Ok(display) => {
                if self.start_program(name, Some(display))?.is_some() {
                    say!(self, "started {name}, 'stop {name}' ends it\n")?;
                }
                Ok(())
            }
            Err(DisplayError::TooMany) => self.write(b"too many windows\n"),
            Err(DisplayError::BadRequest) => self.write(b"that is not a name\n"),
            Err(DisplayError::NoAnswer) => self.write(b"there is no display\n"),
        }
    }

    /// Does what the desktop asks for, which is not trusted. If it asks for what
    /// no program can be called, it is not heard again.
    fn serve_desktop(&mut self, desktop: Handle) -> Result<(), Gone> {
        let mut buffer = [0; MAX_MESSAGE];
        let name = receive(desktop, &mut buffer).unwrap_or(b"");
        let name = core::str::from_utf8(name).unwrap_or("");
        if !is_program_name(name.as_bytes()) {
            let _ = close(desktop);
            self.desktop = None;
            return Ok(());
        }
        self.erase_line()?;
        self.draw(name)?;
        self.restore_line()
    }

    /// Handles one event and shows what it did.
    fn next_event(&mut self) -> Result<Action, Gone> {
        let key = match self.terminal.read()? {
            Event::Key(key) => key,
            Event::Focus(false) => {
                self.editor.let_go();
                return Ok(Action::Nothing);
            }
            Event::Focus(true) | Event::Pointer(_) => return Ok(Action::Nothing),
        };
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

    /// Waits for a key, and meanwhile shows what programs say.
    fn wait(&mut self) -> Result<Wake, Gone> {
        loop {
            let mut handles = [Handle(0); 2 + 2 * MAX_JOBS];
            handles[0] = self.terminal.input();
            let mut count = 1;
            // For each program, the places of its process and its channel.
            let mut places = [(0, None); MAX_JOBS];
            for (job, place) in self.jobs.iter().zip(&mut places) {
                let Some(job) = job else { continue };
                (handles[count], *place) = (job.process, (count, None));
                count += 1;
                // A closed channel would always be ready, so it is left out.
                if job.is_open {
                    (handles[count], place.1) = (job.channel, Some(count));
                    count += 1;
                }
            }
            let desktop = self.desktop.map(|desktop| (count, desktop));
            if let Some((place, desktop)) = desktop {
                handles[place] = desktop;
                count += 1;
            }
            let handles = &handles[..count];
            let mut ready = poll_for(handles, 0).map_err(|_| Gone)?;
            if ready == 0 {
                self.terminal.show()?;
                ready = poll(handles).map_err(|_| Gone)?;
            }
            let is_ready = |place: usize| ready >> place & 1 != 0;
            for (index, (process, channel)) in places.into_iter().enumerate() {
                if channel.is_some_and(is_ready) {
                    self.show_output(index)?;
                } else if process != 0 && is_ready(process) {
                    // It has ended, and everything it sent has been shown.
                    if self.front == Some(index) {
                        self.erase_line()?;
                        return Ok(Wake::Ended);
                    }
                    self.erase_line()?;
                    self.finish(index)?;
                    self.restore_line()?;
                }
            }
            if let Some((_, desktop)) = desktop.filter(|(place, _)| is_ready(*place)) {
                self.serve_desktop(desktop)?;
            }
            // After at most one line from each, so that a key always gets
            // through.
            if is_ready(0) {
                return Ok(Wake::Key(self.next_event()?));
            }
        }
    }

    /// Removes the line that is being typed, with the prompt and the cursor.
    fn erase_line(&mut self) -> Result<(), Gone> {
        let length = self.prompt.len() + self.editor.line().len() + CURSOR.len();
        self.write(&[screen::ERASE; MAX_LINE + 8][..length])
    }

    fn restore_line(&mut self) -> Result<(), Gone> {
        self.terminal.write(self.prompt)?;
        self.terminal.write(self.editor.line())?;
        self.terminal.write(CURSOR)
    }

    /// Reads a line at the prompt, and returns its length.
    fn read_command(&mut self, line: &mut [u8; MAX_LINE]) -> Result<usize, Gone> {
        self.prompt = PROMPT;
        loop {
            self.editor.clear();
            self.restore_line()?;
            loop {
                match self.wait()? {
                    Wake::Key(Action::Submitted) => {
                        let text = self.editor.line();
                        line[..text.len()].copy_from_slice(text);
                        return Ok(text.len());
                    }
                    Wake::Key(Action::Interrupted) => break,
                    _ => {}
                }
            }
        }
    }

    /// Whether Ctrl+C was pressed. Drops everything else that was typed.
    fn interrupted(&mut self) -> Result<bool, Gone> {
        // A command can take long, so what it has said so far is shown.
        self.terminal.show()?;
        while poll_for(&[self.terminal.input()], 0).map_err(|_| Gone)? & 1 != 0 {
            let action = match self.terminal.read()? {
                Event::Key(key) => self.editor.feed(key),
                Event::Focus(false) => {
                    self.editor.let_go();
                    Action::Nothing
                }
                _ => Action::Nothing,
            };
            if action == Action::Interrupted {
                self.write(b"^C\n")?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Opens a path, or says why not.
    fn open(&mut self, path: &str) -> Result<Option<Handle>, Gone> {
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

    fn show_network(&mut self) -> Result<(), Gone> {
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

    /// Starts a program, or says why not. `display` is the right to a window, if
    /// it gets one. Returns its place in `jobs`.
    fn start_program(
        &mut self,
        name: &str,
        display: Option<Handle>,
    ) -> Result<Option<usize>, Gone> {
        let free = self.jobs.iter().position(Option::is_none);
        let (Some(index), Ok((ours, theirs))) = (free, channel()) else {
            let _ = display.map(close);
            self.write(b"there is no room for another program\n")?;
            return Ok(None);
        };
        let path = Line::new(format_args!("programs/{name}"));
        let path = core::str::from_utf8(path.as_bytes()).unwrap_or("");
        let loaded = load_program(self.launcher, self.root, path, name, self.program, theirs);
        let process = match loaded {
            Ok(process) => process,
            Err(problem) => {
                let _ = (close(ours), close(theirs), display.map(close));
                self.explain(problem)?;
                return Ok(None);
            }
        };
        if let Some(display) = display
            && send_handle(ours, b"", display).is_err()
        {
            // It has ended already.
            let _ = close(display);
        }
        let mut job = Job {
            name: [0; MAX_NAME],
            // The kernel refuses longer names.
            name_length: name.len().min(MAX_NAME),
            process,
            channel: ours,
            is_open: true,
        };
        job.name[..job.name_length].copy_from_slice(&name.as_bytes()[..job.name_length]);
        self.jobs[index] = Some(job);
        Ok(Some(index))
    }

    fn explain(&mut self, problem: LoadError) -> Result<(), Gone> {
        match problem {
            LoadError::TooLarge => self.write(b"that program is too large\n"),
            LoadError::File(FileError::WrongKind) | LoadError::Kernel(Error::BadProgram) => {
                self.write(b"that is not a program\n")
            }
            LoadError::File(error) => say!(self, "{}\n", describe(error)),
            LoadError::Kernel(error) => say!(self, "it did not start: {error:?}\n"),
        }
    }

    /// Says how a program ended, once it has, and forgets it.
    fn finish(&mut self, index: usize) -> Result<(), Gone> {
        let Some(job) = self.jobs[index].take() else {
            return Ok(());
        };
        let status = wait(job.process);
        let _ = (close(job.process), close(job.channel));
        let name = job.name();
        match status {
            Ok(ExitStatus::Exited(0)) => say!(self, "{name} ended\n"),
            Ok(ExitStatus::Exited(code)) => say!(self, "{name} ended with code {code}\n"),
            Ok(ExitStatus::Faulted(vector)) => {
                say!(self, "{name} crashed (processor exception {vector})\n")
            }
            Ok(ExitStatus::Stopped) => say!(self, "{name} was stopped\n"),
            Err(error) => say!(self, "{name} was lost: {error:?}\n"),
        }
    }

    fn list_programs(&mut self) -> Result<(), Gone> {
        for job in self.jobs.iter().flatten() {
            let line = Line::new(format_args!("  {}\n", job.name()));
            self.terminal.write(line.as_bytes())?;
        }
        if self.jobs.iter().all(Option::is_none) {
            self.write(b"none\n")?;
        }
        Ok(())
    }

    fn stop_program(&mut self, name: &str) -> Result<(), Gone> {
        let mut jobs = self.jobs.iter().flatten();
        let Some(job) = jobs.find(|job| job.name() == name) else {
            return say!(self, "{name} is not running\n");
        };
        // The console says so once it has ended.
        let _ = stop(job.process);
        Ok(())
    }

    /// Programs that outlive the console could no longer be stopped.
    fn end_programs(&mut self) -> Result<(), Gone> {
        for index in 0..MAX_JOBS {
            if let Some(job) = &self.jobs[index] {
                let _ = stop(job.process);
                self.finish(index)?;
            }
        }
        Ok(())
    }

    /// Passes lines to and from a program until it has ended.
    fn attend(&mut self, index: usize) -> Result<(), Gone> {
        self.front = Some(index);
        self.prompt = b"";
        self.editor.clear();
        self.restore_line()?;
        loop {
            let action = match self.wait()? {
                Wake::Key(action) => action,
                Wake::Ended => {
                    self.front = None;
                    return self.finish(index);
                }
            };
            let Some(job) = &self.jobs[index] else {
                return Ok(());
            };
            match action {
                Action::Submitted => {
                    let sent = try_send(job.channel, self.editor.line(), None);
                    self.editor.clear();
                    // If it has ended instead, the next round says so.
                    if sent == Err(Error::WouldWait) {
                        self.write(b"(it is not reading)\n")?;
                    }
                    self.restore_line()?;
                }
                Action::Interrupted => {
                    let _ = stop(job.process);
                    self.editor.clear();
                    self.restore_line()?;
                }
                _ => {}
            }
        }
    }

    /// Shows one line from a program above the one being typed.
    fn show_output(&mut self, index: usize) -> Result<(), Gone> {
        let Some(job) = &mut self.jobs[index] else {
            return Ok(());
        };
        let mut buffer = [0; MAX_MESSAGE];
        let Ok(message) = receive(job.channel, &mut buffer) else {
            job.is_open = false;
            return Ok(());
        };
        let length = message.len();
        make_safe(&mut buffer[..length]);
        // Whose line it is, unless there is only one that it can be.
        let name = Line::new(format_args!("{}: ", job.name()));
        self.erase_line()?;
        if self.front != Some(index) {
            self.write(name.as_bytes())?;
        }
        self.write(&buffer[..length])?;
        self.write(b"\n")?;
        self.restore_line()
    }
}
