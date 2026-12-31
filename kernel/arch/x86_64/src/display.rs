//! Lets one program at a time show a picture on the whole screen.
//!
//! The program draws in shared memory and says which part has changed. Only the
//! kernel touches the screen's own memory, so it can take the screen back.

use crate::log;
use crate::process::{Endpoint, Object};
use crate::shared_memory::SharedMemory;
use alloc::boxed::Box;
use alloc::sync::Arc;
use alloc::vec;
use ynot_abi::MAX_MESSAGE;
use ynot_abi::display::{DisplayError, DisplayRequest, Rect, encode_size};

const PIXEL: usize = 4;

struct Screen {
    width: u32,
    height: u32,
    picture: Option<Arc<SharedMemory>>,
    /// One row of pixels.
    row: Box<[u8]>,
}

/// Shows pictures until the other end closes, and then gives the screen back to
/// the text. Without a screen, it closes the channel at once.
pub fn serve(client: Endpoint) {
    let Some((width, height)) = log::screen_size() else {
        return;
    };
    let mut screen = Screen {
        width,
        height,
        picture: None,
        row: vec![0; width as usize * PIXEL].into(),
    };
    while let Ok((message, object)) = client.receive_object(MAX_MESSAGE) {
        let answer: Box<[u8]> = match DisplayRequest::decode(&message) {
            Some(DisplayRequest::Size) => encode_size(width, height).into(),
            Some(request) if screen.perform(request, object).is_some() => [0].into(),
            _ => [DisplayError::BadRequest as u8].into(),
        };
        if client.send(answer).is_err() {
            break;
        }
    }
    log::uncover_text();
}

impl Screen {
    /// `None` if the request does not make sense.
    fn perform(&mut self, request: DisplayRequest, object: Option<Object>) -> Option<()> {
        match request {
            // Answered by the caller.
            DisplayRequest::Size => None,
            // The driver has no pointer.
            DisplayRequest::Pointer => None,
            DisplayRequest::Picture { width, height } => {
                let Some(Object::Memory { memory, .. }) = object else {
                    return None;
                };
                // First, because with other sizes the next line could overflow.
                if (width, height) != (self.width, self.height) {
                    return None;
                }
                if memory.len() < width as usize * height as usize * PIXEL {
                    return None;
                }
                self.picture = Some(memory);
                Some(())
            }
            DisplayRequest::Show(rect) => self.show(rect),
            DisplayRequest::Hide => {
                log::uncover_text();
                Some(())
            }
        }
    }

    fn show(&mut self, rect: Rect) -> Option<()> {
        let picture = self.picture.as_ref()?;
        if !rect.is_inside(self.width, self.height) {
            return None;
        }
        log::cover_text();
        let row = &mut self.row[..rect.width as usize * PIXEL];
        for y in rect.y..rect.y + rect.height {
            let start = y as usize * self.width as usize + rect.x as usize;
            picture.read(start * PIXEL, row);
            // Others can run between rows.
            log::draw_pixels(rect.x as usize, y as usize, row);
        }
        Some(())
    }
}
