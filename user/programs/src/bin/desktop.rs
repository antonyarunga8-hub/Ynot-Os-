//! The desktop: what is behind the windows, with a tile for each program that a
//! click starts.
//!
//! `init` sends it the right to the background and the list of programs. It
//! cannot start anything itself. Each message on its channel asks the console for
//! one program by name, and the console then does the same as for `draw`. It ends
//! when the console does.
#![no_std]
#![no_main]

use ynot_desktop::{Clicks, MAX_TILES, State, names, tile, wallpaper};
use ynot_text::{CELL_WIDTH, GLYPH_HEIGHT, GLYPH_WIDTH, glyph};
use ynot_user::abi::display::{DisplayError, Event, PointerEvent, Rect};
use ynot_user::display::{Events, Picture, screen_size};
use ynot_user::files::read;
use ynot_user::{Handle, close, poll, print, receive_handle, try_send};

ynot_user::program!(main);

const MAX_LIST: usize = 512;

const IDLE: u32 = 0x1C_27_38;
const HOVERED: u32 = 0x2B_3A_55;
const PRESSED: u32 = 0x2B_6C_C4;
/// Behind the first letter.
const SIGN: u32 = 0x2F_73_D9;
/// Contrast of at least 4.5:1 against each of them.
const TEXT: u32 = 0xFF_FF_FF;

/// The square with the first letter, from the corner of a tile.
const SIGN_PLACE: Rect = Rect {
    x: 40,
    y: 12,
    width: 48,
    height: 48,
};
const NAME_Y: u32 = 70;

struct Desktop<'a> {
    picture: Picture,
    width: u32,
    height: u32,
    names: [&'a [u8]; MAX_TILES],
    count: usize,
    clicks: Clicks,
}

fn main(first: Option<Handle>) -> u32 {
    let Some(console) = first else {
        return 1;
    };
    let next = || receive_handle(console, &mut [0; 8]).ok()?.1;
    let (Some(display), Some(file)) = (next(), next()) else {
        return 2;
    };
    let mut list = [0; MAX_LIST];
    let length = read(file, 0, &mut list).unwrap_or_else(|error| {
        print!("the list cannot be read: {error:?}");
        0
    });
    let _ = close(file);
    match run(console, display, &list[..length]) {
        // The display service ends with the session, perhaps before the console.
        Ok(()) | Err(DisplayError::NoAnswer) => 0,
        Err(error) => {
            print!("there is no room for it: {error:?}");
            3
        }
    }
}

fn run(console: Handle, display: Handle, list: &[u8]) -> Result<(), DisplayError> {
    let (width, height) = screen_size(display)?;
    let events = Events::new(display)?;
    let mut desktop = Desktop {
        picture: Picture::new(display, width, height)?,
        width,
        height,
        names: [b""; MAX_TILES],
        count: 0,
        clicks: Clicks::default(),
    };
    for (place, name) in desktop.names.iter_mut().zip(names(list)) {
        *place = name;
        desktop.count += 1;
    }
    desktop.draw()?;
    print!("ready, {} programs", desktop.count);
    events.ask()?;
    // Ready once there is an event, or the console has gone.
    while poll(&[events.channel(), console]) == Ok(1) {
        let event = events.receive()?;
        events.ask()?;
        let Event::Pointer(event) = event else {
            continue;
        };
        if let Some(index) = desktop.feed(event)? {
            // If the console has not even read the earlier ones, one less does
            // no harm.
            let _ = try_send(console, desktop.names[index], None);
        }
    }
    Ok(())
}

impl Desktop<'_> {
    fn draw(&self) -> Result<(), DisplayError> {
        // Shown in strips, because a whole screen takes a moment.
        const STRIP: u32 = 50;
        let mut row = [0; 256];
        for y in 0..self.height {
            for x in (0..self.width).step_by(row.len()) {
                let count = (self.width - x).min(row.len() as u32);
                let row = &mut row[..count as usize];
                for (x, pixel) in (x..).zip(row.iter_mut()) {
                    *pixel = wallpaper::pixel(x, y, self.width, self.height);
                }
                self.picture.draw_row(x, y, row);
            }
        }
        for index in 0..self.count {
            self.draw_tile(index);
        }
        for y in (0..self.height).step_by(STRIP as usize) {
            self.picture.show(Rect {
                x: 0,
                y,
                width: self.width,
                height: STRIP.min(self.height - y),
            })?;
        }
        Ok(())
    }

    /// Returns what it covers, if there was room for it.
    fn draw_tile(&self, index: usize) -> Option<Rect> {
        let place = tile(index, self.width, self.height)?;
        self.picture.fill(
            place,
            match self.clicks.state(index) {
                State::Idle => IDLE,
                State::Hovered => HOVERED,
                State::Pressed => PRESSED,
            },
        );
        let sign = Rect {
            x: place.x + SIGN_PLACE.x,
            y: place.y + SIGN_PLACE.y,
            ..SIGN_PLACE
        };
        self.picture.fill(sign, SIGN);
        let name = self.names[index];
        self.write(&name[..1], &sign, sign.y + 6, 5);
        // Every name fits in one of the two sizes.
        let scale = if text_width(name, 2) <= place.width {
            2
        } else {
            1
        };
        self.write(name, &place, place.y + NAME_Y, scale);
        Some(place)
    }

    /// Writes in the middle of a part, which must be wide enough.
    fn write(&self, text: &[u8], part: &Rect, y: u32, scale: u32) {
        let start = part.x + (part.width - text_width(text, scale)) / 2;
        for (index, letter) in text.iter().enumerate() {
            let x = start + index as u32 * CELL_WIDTH as u32 * scale;
            let rows = glyph(*letter);
            for (row, column) in
                (0..GLYPH_HEIGHT).flat_map(|r| (0..GLYPH_WIDTH).map(move |c| (r, c)))
            {
                if rows[row] >> (GLYPH_WIDTH - 1 - column) & 1 == 1 {
                    let dot = Rect {
                        x: x + column as u32 * scale,
                        y: y + row as u32 * scale,
                        width: scale,
                        height: scale,
                    };
                    self.picture.fill(dot, TEXT);
                }
            }
        }
    }

    /// Draws the tiles that change, and returns the one that was clicked.
    fn feed(&mut self, event: PointerEvent) -> Result<Option<usize>, DisplayError> {
        let states = |clicks: &Clicks| core::array::from_fn(|index| clicks.state(index));
        let before: [State; MAX_TILES] = states(&self.clicks);
        let (width, height, count) = (self.width, self.height, self.count);
        let clicked = self.clicks.feed(event, |x, y| {
            (0..count).find(|index| {
                tile(*index, width, height).is_some_and(|tile| {
                    let has = |start: u32, size: u32, place: i32| {
                        u32::try_from(place).is_ok_and(|p| (start..start + size).contains(&p))
                    };
                    has(tile.x, tile.width, x) && has(tile.y, tile.height, y)
                })
            })
        });
        let after: [State; MAX_TILES] = states(&self.clicks);
        for index in (0..count).filter(|index| before[*index] != after[*index]) {
            if let Some(part) = self.draw_tile(index) {
                self.picture.show(part)?;
            }
        }
        Ok(clicked)
    }
}

fn text_width(text: &[u8], scale: u32) -> u32 {
    (text.len() * CELL_WIDTH - 1) as u32 * scale
}
