//! Draws the Mandelbrot set, row by row. Run it with `draw mandelbrot`.
#![no_std]
#![no_main]

use ynot_user::abi::display::Rect;
use ynot_user::display::Picture;
use ynot_user::{Handle, poll, poll_for, receive_handle, send};

ynot_user::program!(main);

const WIDTH: u32 = 640;
const HEIGHT: u32 = 400;
const LIMIT: u32 = 96;
/// Numbers have 24 bits after the point.
const ONE: i64 = 1 << 24;
/// The distance between pixels.
const STEP: i64 = ONE / 200;

/// How many rounds it takes to get out of the circle around the set.
fn rounds(x: i64, y: i64) -> u32 {
    let (mut a, mut b) = (0, 0);
    for round in 0..LIMIT {
        let (aa, bb) = ((a * a) >> 24, (b * b) >> 24);
        if aa + bb > 4 * ONE {
            return round;
        }
        (a, b) = (aa - bb + x, ((2 * a * b) >> 24) + y);
    }
    LIMIT
}

/// Dark blue through light blue to white. The set itself is black.
fn color(rounds: u32) -> u32 {
    if rounds == LIMIT {
        return 0;
    }
    let level = |start: u32, slope: u32| (start + rounds * slope).min(255);
    level(8, 5) << 16 | level(16, 9) << 8 | level(48, 14)
}

fn main(channel: Option<Handle>) -> u32 {
    let Some(channel) = channel else {
        return 1;
    };
    // The console sends the display at once, if it does.
    if poll_for(&[channel], 1000) != Ok(1) {
        let _ = send(channel, b"this needs the screen, so use 'draw mandelbrot'");
        return 0;
    }
    let Ok((_, Some(display))) = receive_handle(channel, &mut [0; 128]) else {
        return 2;
    };
    let Ok(picture) = Picture::new(display, WIDTH, HEIGHT) else {
        let _ = send(channel, b"the screen is too small");
        return 0;
    };
    for y in 0..HEIGHT {
        let mut row = [0; WIDTH as usize];
        for (x, pixel) in row.iter_mut().enumerate() {
            let real = (x as i64 - 440) * STEP;
            let imaginary = (y as i64 - 200) * STEP;
            *pixel = color(rounds(real, imaginary));
        }
        picture.draw_row(0, y, &row);
        let part = Rect {
            x: 0,
            y,
            width: WIDTH,
            height: 1,
        };
        if picture.show(part).is_err() {
            return 3;
        }
    }
    let _ = send(channel, b"done");
    // Stays until it is stopped, or the display ends.
    let _ = poll(&[display]);
    0
}
