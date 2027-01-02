//! The display service. Gets the display device in its first message and answers
//! whether it can use it. Then it gets the mouse and the keyboard, and shows the
//! pictures of its clients in windows, and one behind them, until every client has
//! gone. The messages are described in `ynot_abi::display`.
//!
//! Clients are not trusted. The service never waits for one, and copies pixels
//! without looking at them, because they can change at any time.
#![no_std]
#![no_main]

use ynot_display::windows::{
    KeyUse, Look, Part, Shortcut, Stack, draw_frame, first_place, frame, largest, part_at,
    picture_at,
};
use ynot_display::{Events, News, Pointer, pixel};
use ynot_user::abi::devices::buttons;
use ynot_user::abi::display::{
    Connect, DisplayError, DisplayRequest, Event, MAX_EVENT, PointerEvent, Rect, encode_size,
};
use ynot_user::abi::{MAX_MESSAGE, MAX_NAME};
use ynot_user::devices::{read_key, read_mouse};
use ynot_user::display::{give_picture, hide, screen_size, show};
use ynot_user::memory::{SharedMemory, create, open};
use ynot_user::{Handle, channel, close, poll, print, receive_handle, try_send};

ynot_user::program!(main);

const MAX_CLIENTS: usize = 16;
/// Wider screens are refused. A row must fit on the stack.
const MAX_WIDTH: usize = 4096;
/// Behind all windows, if no client draws there.
const BACKGROUND: u32 = 0x0B_10_1A;

struct Picture {
    memory: SharedMemory,
    /// On the screen. Has room for the frame, except for the background.
    place: Rect,
}

/// Tells a client about the mouse and the keyboard.
struct Listener {
    channel: Handle,
    /// Whether the client waits for an event.
    is_asking: bool,
    events: Events,
}

struct Client {
    channel: Handle,
    title: [u8; MAX_NAME],
    title_length: usize,
    can_close: bool,
    /// Whether it has shown a picture before.
    is_known: bool,
    picture: Option<Picture>,
    listener: Option<Listener>,
}

type Clients = [Option<Client>; MAX_CLIENTS];

/// Whom a channel belongs to.
#[derive(Clone, Copy)]
enum Source {
    Root,
    Mouse,
    Keyboard,
    Client(usize),
    Listener(usize),
}

/// Everything that can be waited for at once.
const MAX_SOURCES: usize = 3 + 2 * MAX_CLIENTS;

struct Service {
    device: Handle,
    width: u32,
    height: u32,
    /// What the screen shows, or will show.
    whole: SharedMemory,
    /// Who can connect others. `None` once it has gone.
    root: Option<Handle>,
    /// `None` if there is none.
    mouse: Option<Handle>,
    keyboard: Option<Handle>,
    shortcut: Shortcut,
    pointer: Pointer,
    clients: Clients,
    /// The client with the right to what is behind the windows.
    background: Option<usize>,
    /// The clients that have a window.
    stack: Stack<MAX_CLIENTS>,
    /// The window that is being moved, and where it is held, from its corner.
    drag: Option<(usize, i64, i64)>,
    /// The window whose cross was pressed.
    closing: Option<usize>,
}

/// The device is gone, or refuses something that it should not.
struct Gone;

impl From<DisplayError> for Gone {
    fn from(_: DisplayError) -> Self {
        Self
    }
}

fn main(first: Option<Handle>) -> u32 {
    let Some(root) = first else {
        return 1;
    };
    let next = || receive_handle(root, &mut [0; MAX_MESSAGE]).ok()?.1;
    let Some(device) = next() else {
        return 2;
    };
    let Ok((width, height)) = screen_size(device) else {
        print!("there is no screen");
        return 0;
    };
    let pixels = width as usize * height as usize;
    let whole = if width as usize <= MAX_WIDTH && largest(width, height).is_some() {
        create(pixels).ok()
    } else {
        None
    };
    let Some((handle, whole)) = whole else {
        print!("no room for a screen of {width} x {height}");
        return 0;
    };
    let given = give_picture(device, handle, width, height);
    if given.is_err() || close(handle).is_err() {
        return 3;
    }
    print!("ready, {width} x {height}");
    // Only now, because whoever starts this needs the keyboard if it fails.
    if !answer(root, &[0], None) {
        return 5;
    }
    let (Some(mouse), Some(keyboard)) = (next(), next()) else {
        return 2;
    };
    let mut service = Service {
        device,
        width,
        height,
        whole,
        root: Some(root),
        mouse: Some(mouse),
        keyboard: Some(keyboard),
        shortcut: Shortcut::default(),
        pointer: Pointer::new(width, height),
        clients: [const { None }; MAX_CLIENTS],
        background: None,
        stack: Stack::new(),
        drag: None,
        closing: None,
    };
    match service.run() {
        Ok(()) => 0,
        Err(Gone) => 4,
    }
}

/// Answers a client, which must have room, because it waits for each answer.
fn answer(channel: Handle, message: &[u8], give: Option<Handle>) -> bool {
    let sent = try_send(channel, message, give).is_ok();
    if let Some(handle) = give.filter(|_| !sent) {
        let _ = close(handle);
    }
    sent
}

impl Client {
    fn part_at(&self, x: u32, y: u32) -> Option<Part> {
        part_at(&self.picture.as_ref()?.place, self.can_close, x, y)
    }
}

/// The window that is in front at a place on the screen, and which part of it.
fn topmost(clients: &Clients, order: &[usize], x: u32, y: u32) -> Option<(usize, Part)> {
    let mut from_front = order.iter().rev();
    from_front.find_map(|index| Some((*index, clients[*index].as_ref()?.part_at(x, y)?)))
}

/// The client whose picture is there, which is the only part that it hears of.
fn topmost_picture(
    clients: &Clients,
    order: &[usize],
    background: Option<usize>,
    x: u32,
    y: u32,
) -> Option<usize> {
    match topmost(clients, order, x, y) {
        Some((index, part)) => (part == Part::Picture).then_some(index),
        None => background.filter(|index| {
            let client = clients[*index].as_ref();
            client.is_some_and(|client| client.picture.is_some())
        }),
    }
}

impl Listener {
    /// Sends the next event if the client asked for it. Returns whether the
    /// client can still be reached.
    fn send(&mut self) -> bool {
        if !self.is_asking {
            return true;
        }
        let Some(event) = self.events.pop() else {
            return true;
        };
        self.is_asking = false;
        answer(self.channel, event.encode(&mut [0; MAX_EVENT]), None)
    }
}

impl Service {
    fn run(&mut self) -> Result<(), Gone> {
        while self.root.is_some() || self.clients.iter().any(Option::is_some) {
            let mut handles = [Handle(0); MAX_SOURCES];
            let mut sources = [Source::Root; MAX_SOURCES];
            let mut count = 0;
            let mut add = |handle, source| {
                (handles[count], sources[count]) = (handle, source);
                count += 1;
            };
            // The root first. So a client that leaves during this round cannot
            // have its place taken before the next.
            if let Some(root) = self.root {
                add(root, Source::Root);
            }
            if let Some(mouse) = self.mouse {
                add(mouse, Source::Mouse);
            }
            if let Some(keyboard) = self.keyboard {
                add(keyboard, Source::Keyboard);
            }
            for (index, client) in self.clients.iter().enumerate() {
                let Some(client) = client else { continue };
                add(client.channel, Source::Client(index));
                if let Some(listener) = &client.listener {
                    add(listener.channel, Source::Listener(index));
                }
            }
            let ready = poll(&handles[..count]).map_err(|_| Gone)?;
            for index in (0..count).filter(|index| ready >> index & 1 != 0) {
                match sources[index] {
                    Source::Root => self.serve_root(handles[index]),
                    Source::Mouse => self.serve_mouse(handles[index])?,
                    Source::Keyboard => self.serve_keyboard(handles[index])?,
                    Source::Client(client) => self.serve(client)?,
                    Source::Listener(client) => self.serve_listener(client, handles[index]),
                }
            }
        }
        Ok(())
    }

    fn serve_root(&mut self, root: Handle) {
        let mut buffer = [0; MAX_MESSAGE];
        let is_open = match receive_handle(root, &mut buffer) {
            Ok((message, given)) => {
                let connect = Connect::decode(message).filter(|_| given.is_none());
                if let Some(unwanted) = given {
                    let _ = close(unwanted);
                }
                let connected = match connect {
                    Some(connect) => self.connect(connect),
                    None => Err(DisplayError::BadRequest),
                };
                match connected {
                    Ok(theirs) => answer(root, &[0], Some(theirs)),
                    Err(error) => answer(root, &[error as u8], None),
                }
            }
            Err(_) => false,
        };
        if !is_open {
            let _ = close(root);
            self.root = None;
        }
    }

    fn connect(&mut self, connect: Connect) -> Result<Handle, DisplayError> {
        let (text, can_close) = match connect {
            Connect::Window { title, can_close } => (title, can_close),
            Connect::Background if self.background.is_some() => {
                return Err(DisplayError::TooMany);
            }
            Connect::Background => (&b""[..], false),
        };
        let free = self.clients.iter().position(Option::is_none);
        let free = free.ok_or(DisplayError::TooMany)?;
        let (channel, theirs) = channel().map_err(|_| DisplayError::TooMany)?;
        if connect == Connect::Background {
            self.background = Some(free);
        }
        let mut title = [0; MAX_NAME];
        title[..text.len()].copy_from_slice(text);
        self.clients[free] = Some(Client {
            channel,
            title,
            title_length: text.len(),
            can_close,
            is_known: false,
            picture: None,
            listener: None,
        });
        Ok(theirs)
    }

    fn serve(&mut self, index: usize) -> Result<(), Gone> {
        let Some(client) = &self.clients[index] else {
            return Ok(());
        };
        let channel = client.channel;
        let mut buffer = [0; MAX_MESSAGE];
        let Ok((message, given)) = receive_handle(channel, &mut buffer) else {
            return self.drop_client(index);
        };
        let request = DisplayRequest::decode(message);
        let memory = given.and_then(|handle| {
            let memory = open(handle).ok();
            let _ = close(handle);
            memory
        });
        let is_open = if request == Some(DisplayRequest::Size) {
            let (width, height) = self.largest(index);
            answer(channel, &encode_size(width, height), None)
        } else {
            // The outer result is about the device, the inner about the client.
            let done = match request {
                Some(DisplayRequest::Picture { width, height }) => {
                    self.set_picture(index, Rect::of_size(width, height), memory)?
                }
                Some(DisplayRequest::Show(part)) => self.show_part(index, part)?,
                Some(DisplayRequest::Hide) => {
                    self.remove_picture(index)?;
                    Ok(())
                }
                Some(DisplayRequest::Events) if memory.is_none() => {
                    let (code, theirs) = match self.listen(index) {
                        Ok(theirs) => (0, Some(theirs)),
                        Err(error) => (error as u8, None),
                    };
                    return if answer(channel, &[code], theirs) {
                        Ok(())
                    } else {
                        self.drop_client(index)
                    };
                }
                _ => Err(DisplayError::BadRequest),
            };
            let code = done.map_or_else(|error| error as u8, |()| 0);
            answer(channel, &[code], None)
        };
        if is_open {
            Ok(())
        } else {
            self.drop_client(index)
        }
    }

    fn drop_client(&mut self, index: usize) -> Result<(), Gone> {
        self.remove_picture(index)?;
        self.background.take_if(|background| *background == index);
        if let Some(client) = self.clients[index].take() {
            let _ = close(client.channel);
            if let Some(listener) = client.listener {
                let _ = close(listener.channel);
            }
        }
        Ok(())
    }

    /// Opens a channel for events, and returns the client's end.
    fn listen(&mut self, index: usize) -> Result<Handle, DisplayError> {
        let client = self.clients[index].as_mut();
        let client = client.ok_or(DisplayError::BadRequest)?;
        // Before the old one closes, so that they cannot be mistaken.
        let (channel, theirs) = channel().map_err(|_| DisplayError::TooMany)?;
        let old = client.listener.replace(Listener {
            channel,
            is_asking: false,
            events: Events::new(),
        });
        if let Some(old) = old {
            let _ = close(old.channel);
        }
        if self.stack.front() == Some(index) {
            self.send_event(index, Event::Focus(true));
        }
        if self.pointer.owner() == Some(index) {
            self.tell(News::At(index));
        }
        Ok(theirs)
    }

    /// A client asks for the next event. `channel` is where, and can have been
    /// replaced in the meantime.
    fn serve_listener(&mut self, index: usize, channel: Handle) {
        let Some(client) = &mut self.clients[index] else {
            return;
        };
        let Some(listener) = client.listener.as_mut().filter(|l| l.channel == channel) else {
            return;
        };
        let mut buffer = [0; MAX_MESSAGE];
        let is_right = match receive_handle(channel, &mut buffer) {
            Ok((message, None)) => message.is_empty() && !listener.is_asking,
            Ok((_, Some(unwanted))) => {
                let _ = close(unwanted);
                false
            }
            Err(_) => false,
        };
        listener.is_asking = true;
        if !is_right || !listener.send() {
            let _ = close(channel);
            client.listener = None;
        }
    }

    fn send_event(&mut self, index: usize, event: Event) {
        let Some(client) = &mut self.clients[index] else {
            return;
        };
        let Some(listener) = &mut client.listener else {
            return;
        };
        listener.events.push(event);
        if !listener.send() {
            let _ = close(listener.channel);
            client.listener = None;
        }
    }

    fn tell(&mut self, news: News) {
        let (News::At(index) | News::Left(index)) = news;
        let client = self.clients[index].as_ref();
        let event = match (news, client.and_then(|client| client.picture.as_ref())) {
            (News::At(_), Some(picture)) => PointerEvent {
                present: true,
                buttons: self.pointer.buttons,
                x: self.pointer.x as i32 - picture.place.x as i32,
                y: self.pointer.y as i32 - picture.place.y as i32,
            },
            _ => PointerEvent::default(),
        };
        self.send_event(index, Event::Pointer(event));
    }

    fn serve_mouse(&mut self, mouse: Handle) -> Result<(), Gone> {
        let Ok(event) = read_mouse(mouse) else {
            // Everything else works without it.
            let _ = close(mouse);
            self.mouse = None;
            return Ok(());
        };
        let before = self.pointer.area();
        let held = self.pointer.buttons;
        let (clients, order) = (&self.clients, self.stack.windows());
        let background = self.background;
        let hit = |x, y| topmost_picture(clients, order, background, x, y);
        let news = self.pointer.feed(event, hit);
        news.into_iter().flatten().for_each(|news| self.tell(news));
        if !self.has_screen() {
            return Ok(());
        }
        let screen = Rect::of_size(self.width, self.height);
        for area in [before, self.pointer.area()] {
            if let Some(part) = area.intersection(&screen) {
                self.redraw(part)?;
            }
        }
        if held == 0 && event.buttons & buttons::LEFT != 0 {
            self.press()?;
        }
        if event.buttons == 0 {
            self.drag = None;
            let (x, y) = (self.pointer.x, self.pointer.y);
            let below = topmost(&self.clients, self.stack.windows(), x, y);
            if let Some(index) = self.closing.take()
                && below == Some((index, Part::Cross))
            {
                return self.drop_client(index);
            }
        }
        self.move_window()
    }

    /// The left button was pressed, with no other one held.
    fn press(&mut self) -> Result<(), Gone> {
        let (x, y) = (self.pointer.x, self.pointer.y);
        let Some((index, part)) = topmost(&self.clients, self.stack.windows(), x, y) else {
            return Ok(());
        };
        match part {
            Part::Title => {
                let picture = self.clients[index]
                    .as_ref()
                    .and_then(|c| c.picture.as_ref());
                self.drag = picture.map(|picture| {
                    let corner = frame(&picture.place);
                    let (x, y) = (x as i64, y as i64);
                    (index, x - corner.x as i64, y - corner.y as i64)
                });
            }
            Part::Cross => self.closing = Some(index),
            Part::Picture | Part::Border => {}
        }
        if self.stack.front() == Some(index) {
            return Ok(());
        }
        self.change_order(|stack| stack.raise(index))
    }

    /// Changes which window is in front, and tells both.
    fn change_order(&mut self, change: impl FnOnce(&mut Stack<MAX_CLIENTS>)) -> Result<(), Gone> {
        let before = self.stack.front();
        change(&mut self.stack);
        let after = self.stack.front();
        if before != after {
            if let Some(before) = before {
                self.send_event(before, Event::Focus(false));
            }
            if let Some(after) = after {
                self.send_event(after, Event::Focus(true));
            }
        }
        self.refresh()
    }

    /// The picture of the background, if there is one.
    fn backdrop(&self) -> Option<&Picture> {
        self.clients[self.background?].as_ref()?.picture.as_ref()
    }

    /// Without a picture, the screen belongs to the text.
    fn has_screen(&self) -> bool {
        self.stack.front().is_some() || self.backdrop().is_some()
    }

    /// Pictures have come, gone or changed their order.
    fn refresh(&mut self) -> Result<(), Gone> {
        self.settle_pointer();
        if self.has_screen() {
            self.redraw(Rect::of_size(self.width, self.height))
        } else {
            Ok(hide(self.device)?)
        }
    }

    /// Lets the window that is being moved follow the pointer.
    fn move_window(&mut self) -> Result<(), Gone> {
        let Some((index, x, y)) = self.drag else {
            return Ok(());
        };
        let client = self.clients[index].as_mut();
        let Some(picture) = client.and_then(|client| client.picture.as_mut()) else {
            return Ok(());
        };
        let (x, y) = (self.pointer.x as i64 - x, self.pointer.y as i64 - y);
        let before = picture.place;
        let place = picture_at(before, x, y, self.width, self.height);
        if place == before {
            return Ok(());
        }
        picture.place = place;
        // Both at once, so that nothing flickers.
        self.redraw(frame(&before).union(&frame(&place)))
    }

    fn serve_keyboard(&mut self, keyboard: Handle) -> Result<(), Gone> {
        let Ok(key) = read_key(keyboard) else {
            print!("there is no keyboard");
            let _ = close(keyboard);
            self.keyboard = None;
            return Ok(());
        };
        // Always, so that it does not miss a release.
        let used = self.shortcut.feed(&key);
        let Some(front) = self.stack.front() else {
            return Ok(());
        };
        match used {
            KeyUse::Forward => self.send_event(front, Event::Key(key)),
            KeyUse::Switch => self.change_order(|stack| stack.lower(front))?,
            KeyUse::Nothing => {}
        }
        Ok(())
    }

    fn settle_pointer(&mut self) {
        let (clients, order) = (&self.clients, self.stack.windows());
        let background = self.background;
        let hit = |x, y| topmost_picture(clients, order, background, x, y);
        let news = self.pointer.settle(hit);
        news.into_iter().flatten().for_each(|news| self.tell(news));
    }

    /// The largest picture of a client, and for the background the only one.
    fn largest(&self, index: usize) -> (u32, u32) {
        if self.background == Some(index) {
            return (self.width, self.height);
        }
        // Checked before the service began.
        largest(self.width, self.height).unwrap_or((0, 0))
    }

    /// The picture of a client is about to go, or has just gone.
    fn part_from_pointer(&mut self, index: usize) {
        if self.pointer.forget(index) {
            self.tell(News::Left(index));
        }
    }

    fn set_picture(
        &mut self,
        index: usize,
        size: Rect,
        memory: Option<SharedMemory>,
    ) -> Result<Result<(), DisplayError>, Gone> {
        // The size is checked first, so that nothing below can overflow.
        let (width, height) = self.largest(index);
        let is_background = self.background == Some(index);
        let fits = if is_background {
            size == Rect::of_size(width, height)
        } else {
            !size.is_empty() && size.is_inside(width, height)
        };
        let needed = || size.width as usize * size.height as usize;
        let Some(memory) = memory.filter(|memory| fits && memory.len() >= needed()) else {
            return Ok(Err(DisplayError::BadRequest));
        };
        // What the client knows about the pointer is about the old picture.
        self.part_from_pointer(index);
        let others = self.stack.windows().len();
        let Some(client) = &mut self.clients[index] else {
            return Ok(Err(DisplayError::BadRequest));
        };
        if is_background {
            client.picture = Some(Picture {
                memory,
                place: size,
            });
            self.refresh()?;
            return Ok(Ok(()));
        }
        let old = client.picture.as_ref().map(|picture| frame(&picture.place));
        let place = match &old {
            // Stays where it is, if it can.
            Some(old) => {
                let (x, y) = (old.x as i64, old.y as i64);
                picture_at(size, x, y, self.width, self.height)
            }
            None => first_place(size, others, self.width, self.height),
        };
        client.picture = Some(Picture { memory, place });
        let is_known = core::mem::replace(&mut client.is_known, true);
        self.change_order(|stack| match (old, is_known) {
            (Some(_), _) => {}
            (None, false) => stack.raise(index),
            (None, true) => stack.lower(index),
        })?;
        Ok(Ok(()))
    }

    fn show_part(&mut self, index: usize, part: Rect) -> Result<Result<(), DisplayError>, Gone> {
        let picture = self.clients[index]
            .as_ref()
            .and_then(|c| c.picture.as_ref());
        let Some(place) = picture.map(|picture| picture.place) else {
            return Ok(Err(DisplayError::BadRequest));
        };
        if !part.is_inside(place.width, place.height) {
            return Ok(Err(DisplayError::BadRequest));
        }
        self.redraw(Rect {
            x: place.x + part.x,
            y: place.y + part.y,
            ..part
        })?;
        Ok(Ok(()))
    }

    fn remove_picture(&mut self, index: usize) -> Result<(), Gone> {
        let client = self.clients[index].as_mut();
        if client.and_then(|client| client.picture.take()).is_none() {
            return Ok(());
        }
        self.part_from_pointer(index);
        self.drag.take_if(|(dragged, ..)| *dragged == index);
        self.closing.take_if(|closing| *closing == index);
        self.change_order(|stack| stack.remove(index))
    }

    /// Puts a part of the screen together and shows it.
    fn redraw(&mut self, part: Rect) -> Result<(), Gone> {
        let mut row = [0; MAX_WIDTH];
        for y in part.y..part.y + part.height {
            let line = Rect {
                y,
                height: 1,
                ..part
            };
            let row = &mut row[..part.width as usize];
            match self.backdrop() {
                Some(picture) => {
                    let start = y as usize * self.width as usize + part.x as usize;
                    picture.memory.read(start, row);
                }
                None => row.fill(BACKGROUND),
            }
            for index in self.stack.windows() {
                let Some(client) = &self.clients[*index] else {
                    continue;
                };
                let Some(picture) = &client.picture else {
                    continue;
                };
                let place = picture.place;
                let look = Look {
                    title: &client.title[..client.title_length],
                    can_close: client.can_close,
                    is_front: self.stack.front() == Some(*index),
                };
                draw_frame(&look, &place, part.x, y, row);
                if let Some(both) = place.intersection(&line) {
                    let start = (y - place.y) as usize * place.width as usize;
                    let target = (both.x - part.x) as usize;
                    let target = &mut row[target..][..both.width as usize];
                    let from = start + (both.x - place.x) as usize;
                    picture.memory.read(from, target);
                }
            }
            if self.pointer.is_visible
                && let Some(both) = self.pointer.area().intersection(&line)
            {
                for x in both.x..both.x + both.width {
                    if let Some(color) = pixel(x - self.pointer.x, y - self.pointer.y) {
                        row[(x - part.x) as usize] = color;
                    }
                }
            }
            let start = y as usize * self.width as usize;
            self.whole.write(start + part.x as usize, row);
        }
        Ok(show(self.device, part)?)
    }
}
