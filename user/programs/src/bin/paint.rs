//! Paints with the mouse. Run it with `draw paint`. The left button paints, the
//! right one wipes, and a click at the top picks a color.
#![no_std]
#![no_main]

use ynot_user::abi::devices::buttons;
use ynot_user::abi::display::{DisplayError, Event, Rect};
use ynot_user::display::{Events, Picture, from_console};
use ynot_user::{Handle, send};

ynot_user::program!(main);

const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;
/// The height of the row of colors.
const BAR: u32 = 40;
const PAPER: u32 = 0xF7_F5_EE;
const COLORS: [u32; 6] = [
    0x1B_1F_2A, 0xD6_3A_2F, 0xE8_9B_1C, 0x2E_8B_57, 0x2B_6C_C4, 0x8A_4F_BF,
];
const SWATCH: u32 = WIDTH / COLORS.len() as u32;
/// Brushes are this far from the middle to the edge.
const BRUSH: i32 = 2;
const WIPER: i32 = 9;

struct Paper {
    picture: Picture,
}

impl Paper {
    /// The part of a square around a place that is on the paper.
    fn square(&self, x: i32, y: i32, radius: i32) -> Option<Rect> {
        let clip = |from: i32, low: u32, high: u32| {
            let start = from.saturating_sub(radius).clamp(low as i32, high as i32);
            let end = from.saturating_add(radius + 1);
            (start as u32, end.clamp(low as i32, high as i32) as u32)
        };
        let (left, right) = clip(x, 0, WIDTH);
        let (top, bottom) = clip(y, BAR, HEIGHT);
        (left < right && top < bottom).then(|| Rect {
            x: left,
            y: top,
            width: right - left,
            height: bottom - top,
        })
    }

    /// Paints from one place to another, both of which can be outside.
    fn line(
        &self,
        from: (i32, i32),
        to: (i32, i32),
        radius: i32,
        color: u32,
    ) -> Result<(), DisplayError> {
        let (across, down) = (to.0 - from.0, to.1 - from.1);
        let steps = across.abs().max(down.abs()).max(1);
        for step in 0..=steps {
            let place = (from.0 + across * step / steps, from.1 + down * step / steps);
            if let Some(part) = self.square(place.0, place.1, radius) {
                self.picture.fill(part, color);
            }
        }
        // All of it at once, which is less work than every step.
        let middle = ((from.0 + to.0) / 2, (from.1 + to.1) / 2);
        let reach = across.abs().max(down.abs()) / 2 + radius + 1;
        match self.square(middle.0, middle.1, reach) {
            Some(part) => self.picture.show(part),
            None => Ok(()),
        }
    }

    /// Marks the chosen color with a bar below it.
    fn show_colors(&self, chosen: usize) -> Result<(), DisplayError> {
        let bar = Rect::of_size(WIDTH, BAR);
        self.picture.fill(bar, COLORS[chosen]);
        for (index, color) in COLORS.into_iter().enumerate() {
            let left = index as u32 * SWATCH;
            // The last one gets what the division leaves over.
            let is_last = index == COLORS.len() - 1;
            let swatch = Rect {
                x: left,
                y: 0,
                width: if is_last { WIDTH - left } else { SWATCH },
                height: BAR - 8,
            };
            self.picture.fill(swatch, color);
        }
        self.picture.show(bar)
    }
}

fn main(channel: Option<Handle>) -> u32 {
    let Some(channel) = channel else {
        return 1;
    };
    let Some(display) = from_console(channel) else {
        let _ = send(channel, b"this needs the screen, so use 'draw paint'");
        return 0;
    };
    let Ok(picture) = Picture::new(display, WIDTH, HEIGHT) else {
        let _ = send(channel, b"the screen is too small");
        return 0;
    };
    // Ends once the window has been closed.
    match paint(display, Paper { picture }) {
        Ok(()) | Err(DisplayError::NoAnswer) => 0,
        Err(_) => 3,
    }
}

fn paint(display: Handle, paper: Paper) -> Result<(), DisplayError> {
    let events = Events::new(display)?;
    let mut chosen = 0;
    paper.picture.fill(Rect::of_size(WIDTH, HEIGHT), PAPER);
    paper.show_colors(chosen)?;
    paper.picture.show_all()?;
    // Where the last event was, and its buttons.
    let mut before = None;
    loop {
        let Event::Pointer(event) = events.next()? else {
            continue;
        };
        if !event.present {
            before = None;
            continue;
        }
        let place = (event.x, event.y);
        let (from, held) = before.unwrap_or((place, 0));
        before = Some((place, event.buttons));
        let is_click = held == 0 && event.buttons & buttons::LEFT != 0;
        if is_click && (0..BAR as i32).contains(&event.y) {
            chosen = (event.x.max(0) as u32 / SWATCH).min(COLORS.len() as u32 - 1) as usize;
            paper.show_colors(chosen)?;
        } else if event.buttons & buttons::LEFT != 0 {
            paper.line(from, place, BRUSH, COLORS[chosen])?;
        } else if event.buttons & buttons::RIGHT != 0 {
            paper.line(from, place, WIPER, PAPER)?;
        }
    }
}
