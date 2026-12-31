//! The display service. Gets the display device in its first message, then puts
//! the pictures of its clients together until every one has gone. The messages
//! are described in `ynot_abi::display`.
//!
//! Clients are not trusted. The service never waits for one, and copies pixels
//! without looking at them, because they can change at any time.
#![no_std]
#![no_main]

use ynot_user::abi::MAX_MESSAGE;
use ynot_user::abi::display::{CONNECT, DisplayError, DisplayRequest, Rect, encode_size};
use ynot_user::display::{give_picture, hide, screen_size, show};
use ynot_user::memory::{SharedMemory, create, open};
use ynot_user::{Handle, channel, close, poll, print, receive_handle, try_send};

ynot_user::program!(main);

const MAX_CLIENTS: usize = 16;
/// Wider screens are refused. A row must fit on the stack.
const MAX_WIDTH: usize = 4096;
/// Behind all pictures.
const BACKGROUND: u32 = 0x0B_10_1A;

struct Picture {
    memory: SharedMemory,
    /// On the screen, and inside it.
    place: Rect,
    /// Higher numbers are in front.
    order: u64,
}

struct Client {
    channel: Handle,
    picture: Option<Picture>,
}

struct Service {
    device: Handle,
    width: u32,
    height: u32,
    /// What the screen shows, or will show.
    whole: SharedMemory,
    /// Who can connect others. `None` once it has gone.
    root: Option<Handle>,
    clients: [Option<Client>; MAX_CLIENTS],
    next_order: u64,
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
    let Ok((_, Some(device))) = receive_handle(root, &mut [0; MAX_MESSAGE]) else {
        return 2;
    };
    let Ok((width, height)) = screen_size(device) else {
        print!("there is no screen");
        return 0;
    };
    let pixels = width as usize * height as usize;
    let whole = if width as usize <= MAX_WIDTH {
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
    let mut service = Service {
        device,
        width,
        height,
        whole,
        root: Some(root),
        clients: [const { None }; MAX_CLIENTS],
        next_order: 0,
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

impl Service {
    fn run(&mut self) -> Result<(), Gone> {
        while self.root.is_some() || self.clients.iter().any(Option::is_some) {
            let mut handles = [Handle(0); 1 + MAX_CLIENTS];
            // Which client each handle belongs to, or none for the root.
            let mut owners = [None; 1 + MAX_CLIENTS];
            let mut count = 0;
            if let Some(root) = self.root {
                handles[0] = root;
                count = 1;
            }
            for (index, client) in self.clients.iter().enumerate() {
                if let Some(client) = client {
                    (handles[count], owners[count]) = (client.channel, Some(index));
                    count += 1;
                }
            }
            let ready = poll(&handles[..count]).map_err(|_| Gone)?;
            for (index, owner) in owners[..count].iter().enumerate() {
                if ready >> index & 1 == 0 {
                    continue;
                }
                match owner {
                    Some(client) => self.serve(*client)?,
                    None => self.serve_root(handles[index]),
                }
            }
        }
        Ok(())
    }

    fn serve_root(&mut self, root: Handle) {
        let mut buffer = [0; MAX_MESSAGE];
        let is_open = match receive_handle(root, &mut buffer) {
            Ok((message, given)) => {
                let is_right = message == CONNECT && given.is_none();
                if let Some(unwanted) = given {
                    let _ = close(unwanted);
                }
                let connected = match is_right {
                    true => self.connect(),
                    false => Err(DisplayError::BadRequest),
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

    fn connect(&mut self) -> Result<Handle, DisplayError> {
        let free = self.clients.iter_mut().find(|client| client.is_none());
        let free = free.ok_or(DisplayError::TooMany)?;
        let (channel, theirs) = channel().map_err(|_| DisplayError::TooMany)?;
        *free = Some(Client {
            channel,
            picture: None,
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
            answer(channel, &encode_size(self.width, self.height), None)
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
        if let Some(client) = self.clients[index].take() {
            let _ = close(client.channel);
        }
        Ok(())
    }

    fn set_picture(
        &mut self,
        index: usize,
        size: Rect,
        memory: Option<SharedMemory>,
    ) -> Result<Result<(), DisplayError>, Gone> {
        // The size is checked first, so that nothing below can overflow.
        let fits = !size.is_empty() && size.is_inside(self.width, self.height);
        let needed = || size.width as usize * size.height as usize;
        let Some(memory) = memory.filter(|memory| fits && memory.len() >= needed()) else {
            return Ok(Err(DisplayError::BadRequest));
        };
        self.next_order += 1;
        if let Some(client) = &mut self.clients[index] {
            client.picture = Some(Picture {
                memory,
                place: size.centred_in(self.width, self.height),
                order: self.next_order,
            });
        }
        self.redraw(Rect::of_size(self.width, self.height))?;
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
        if self.pictures().next().is_some() {
            return self.redraw(Rect::of_size(self.width, self.height));
        }
        Ok(hide(self.device)?)
    }

    fn pictures(&self) -> impl Iterator<Item = &Picture> {
        self.clients
            .iter()
            .flatten()
            .filter_map(|c| c.picture.as_ref())
    }

    /// Puts a part of the screen together and shows it.
    fn redraw(&mut self, part: Rect) -> Result<(), Gone> {
        // From the back to the front.
        let mut sorted = [None; MAX_CLIENTS];
        for (slot, picture) in sorted.iter_mut().zip(self.pictures()) {
            *slot = Some(picture);
        }
        sorted.sort_unstable_by_key(|picture| picture.map_or(u64::MAX, |p| p.order));
        let mut row = [0; MAX_WIDTH];
        for y in part.y..part.y + part.height {
            let line = Rect {
                y,
                height: 1,
                ..part
            };
            let row = &mut row[..part.width as usize];
            row.fill(BACKGROUND);
            for picture in sorted.iter().flatten() {
                let place = picture.place;
                if let Some(both) = place.intersection(&line) {
                    let start = (y - place.y) as usize * place.width as usize;
                    let target = (both.x - part.x) as usize;
                    let target = &mut row[target..][..both.width as usize];
                    picture
                        .memory
                        .read(start + (both.x - place.x) as usize, target);
                }
            }
            let start = y as usize * self.width as usize;
            self.whole.write(start + part.x as usize, row);
        }
        Ok(show(self.device, part)?)
    }
}
