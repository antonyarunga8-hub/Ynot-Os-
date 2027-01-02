//! Showing a picture, and the messages that the display service itself uses.

use crate::memory::{self, SharedMemory};
use crate::{Handle, close, poll_for, receive, receive_handle, send, send_handle};
use ynot_abi::MAX_NAME;
use ynot_abi::display::{
    Connect, DisplayError, DisplayRequest, Event, MAX_EVENT, MAX_REQUEST, Rect, SIZE_ANSWER,
    decode_size,
};

type Answer = ([u8; SIZE_ANSWER], usize, Option<Handle>);

/// Works for the driver and for the service, because they speak alike.
fn ask(display: Handle, message: &[u8], give: Option<Handle>) -> Result<Answer, DisplayError> {
    let sent = match give {
        Some(handle) => send_handle(display, message, handle).inspect_err(|_| {
            let _ = close(handle);
        }),
        None => send(display, message),
    };
    sent.map_err(|_| DisplayError::NoAnswer)?;
    let mut buffer = [0; SIZE_ANSWER];
    let (answer, given) =
        receive_handle(display, &mut buffer).map_err(|_| DisplayError::NoAnswer)?;
    let length = answer.len();
    match buffer[0] {
        _ if length == 0 => Err(DisplayError::NoAnswer),
        0 => Ok((buffer, length, given)),
        code => Err(DisplayError::from_code(code)),
    }
}

fn request(
    display: Handle,
    request: DisplayRequest,
    give: Option<Handle>,
) -> Result<Answer, DisplayError> {
    ask(display, request.encode(&mut [0; MAX_REQUEST]), give)
}

/// Asks for a new channel with the right to one window with this title.
pub fn connect(service: Handle, title: &str, can_close: bool) -> Result<Handle, DisplayError> {
    connect_as(
        service,
        Connect::Window {
            title: title.as_bytes(),
            can_close,
        },
    )
}

/// Asks for a new channel with the right to what is behind the windows.
pub fn connect_background(service: Handle) -> Result<Handle, DisplayError> {
    connect_as(service, Connect::Background)
}

fn connect_as(service: Handle, connect: Connect) -> Result<Handle, DisplayError> {
    let (_, _, given) = ask(service, connect.encode(&mut [0; 2 + MAX_NAME]), None)?;
    given.ok_or(DisplayError::NoAnswer)
}

/// The width and height of the screen, or from the service, of the largest
/// picture that can be shown.
pub fn screen_size(display: Handle) -> Result<(u32, u32), DisplayError> {
    let (answer, length, _) = request(display, DisplayRequest::Size, None)?;
    decode_size(&answer[1..length]).ok_or(DisplayError::NoAnswer)
}

/// Offers memory that holds a picture, with a handle that only allows reading.
pub fn give_picture(
    display: Handle,
    memory: Handle,
    width: u32,
    height: u32,
) -> Result<(), DisplayError> {
    let view = memory::read_only(memory).map_err(|_| DisplayError::NoAnswer)?;
    let picture = DisplayRequest::Picture { width, height };
    request(display, picture, Some(view)).map(drop)
}

/// Shows a part of the picture that has changed. Waits until it is visible.
pub fn show(display: Handle, part: Rect) -> Result<(), DisplayError> {
    request(display, DisplayRequest::Show(part), None).map(drop)
}

pub fn hide(display: Handle) -> Result<(), DisplayError> {
    request(display, DisplayRequest::Hide, None).map(drop)
}

/// Waits for the console to send the right to show a picture, which it does at
/// once if the program was run with `draw`.
pub fn from_console(console: Handle) -> Option<Handle> {
    if poll_for(&[console], 1000) != Ok(1) {
        return None;
    }
    receive_handle(console, &mut [0; 128]).ok()?.1
}

/// What the mouse and the keyboard do in a program's window.
pub struct Events(Handle);

impl Events {
    /// `display` is what [`connect`] returned. Ends an earlier one.
    pub fn new(display: Handle) -> Result<Self, DisplayError> {
        let (_, _, given) = request(display, DisplayRequest::Events, None)?;
        given.map(Self).ok_or(DisplayError::NoAnswer)
    }

    /// Waits for the next event.
    pub fn next(&self) -> Result<Event, DisplayError> {
        self.ask()?;
        self.receive()
    }

    /// Asks for the next event. The channel is ready to be received from once
    /// there is one. Must not be used twice without [`Self::receive`].
    pub fn ask(&self) -> Result<(), DisplayError> {
        send(self.0, b"").map_err(|_| DisplayError::NoAnswer)
    }

    pub fn receive(&self) -> Result<Event, DisplayError> {
        let mut buffer = [0; MAX_EVENT];
        let event = receive(self.0, &mut buffer).map_err(|_| DisplayError::NoAnswer)?;
        Event::decode(event).ok_or(DisplayError::NoAnswer)
    }

    pub fn channel(&self) -> Handle {
        self.0
    }
}

/// A picture on the screen. It starts black, and goes when the channel closes.
pub struct Picture {
    display: Handle,
    memory: SharedMemory,
    width: u32,
    height: u32,
}

impl Picture {
    /// `display` is what [`connect`] returned.
    pub fn new(display: Handle, width: u32, height: u32) -> Result<Self, DisplayError> {
        let pixels = (width as usize).checked_mul(height as usize);
        let pixels = pixels.ok_or(DisplayError::BadRequest)?;
        let (handle, memory) = memory::create(pixels).map_err(|_| DisplayError::TooMany)?;
        let given = give_picture(display, handle, width, height);
        let _ = close(handle);
        given.map(|()| Self {
            display,
            memory,
            width,
            height,
        })
    }

    /// What this was created with. Closing it takes the picture away.
    pub fn channel(&self) -> Handle {
        self.display
    }

    /// Changes pixels to the right of a place, `0x00RRGGBB` each. Nobody sees
    /// them before [`Self::show`]. Panics if they do not fit into the row.
    pub fn draw_row(&self, x: u32, y: u32, pixels: &[u32]) {
        assert!(y < self.height && x as usize + pixels.len() <= self.width as usize);
        let start = y as usize * self.width as usize + x as usize;
        self.memory.write(start, pixels);
    }

    /// Fills a part, which must be inside.
    pub fn fill(&self, part: Rect, color: u32) {
        assert!(part.is_inside(self.width, self.height));
        for y in part.y..part.y + part.height {
            let start = y as usize * self.width as usize + part.x as usize;
            self.memory.fill(start, part.width as usize, color);
        }
    }

    pub fn show(&self, part: Rect) -> Result<(), DisplayError> {
        show(self.display, part)
    }

    pub fn show_all(&self) -> Result<(), DisplayError> {
        self.show(Rect::of_size(self.width, self.height))
    }
}
