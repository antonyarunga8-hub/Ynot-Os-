//! Replaces `init` in a test image. Opens windows, and checks who hears of keys
//! and clicks. `tools/ynot.py` types and uses the mouse after each "windows:" in
//! the log, and checks the pixels on the screen.
#![no_std]
#![no_main]

use ynot_programs::start_display;
use ynot_user::abi::ExitStatus::Exited;
use ynot_user::abi::MAX_NAME;
use ynot_user::abi::devices::buttons::LEFT;
use ynot_user::abi::devices::init;
use ynot_user::abi::display::{DisplayError, Event, PointerEvent, Rect};
use ynot_user::display::{
    Events, Picture, connect, connect_background, give_picture, hide, screen_size,
};
use ynot_user::memory;
use ynot_user::{Handle, close, print, receive, send, wait};

ynot_user::program!(main);

const RED: u32 = 0xFF_00_00;
const GREEN: u32 = 0x00_FF_00;
const BLUE: u32 = 0x00_00_FF;
const BACKGROUND_COLOR: u32 = 0x40_40_40;
const SMALL: (u32, u32) = (200, 100);

type Outcome<T = ()> = Result<T, &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match run(launcher) {
        Ok(()) => {
            print!("window test passed");
            0
        }
        Err(problem) => {
            print!("WINDOWS FAILED: {problem}");
            2
        }
    }
}

fn check(good: bool, problem: &'static str) -> Outcome {
    if good { Ok(()) } else { Err(problem) }
}

struct Window {
    display: Handle,
    events: Events,
    picture: Picture,
}

fn open(service: Handle, title: &str, (width, height): (u32, u32), color: u32) -> Outcome<Window> {
    // Only red has a cross.
    let display = connect(service, title, color == RED).map_err(|_| "not connected")?;
    let events = Events::new(display).map_err(|_| "no events")?;
    let picture = draw(display, (width, height), color)?;
    Ok(Window {
        display,
        events,
        picture,
    })
}

fn draw(display: Handle, (width, height): (u32, u32), color: u32) -> Outcome<Picture> {
    let picture = Picture::new(display, width, height).map_err(|_| "no picture")?;
    picture.fill(Rect::of_size(width, height), color);
    picture.show_all().map_err(|_| "not shown")?;
    Ok(picture)
}

impl Window {
    fn expect(&self, expected: Event) -> Outcome {
        let event = self.events.next().map_err(|_| "no event")?;
        if event == expected {
            return Ok(());
        }
        print!("got {event:?} instead of {expected:?}");
        Err("the wrong event")
    }

    /// The next events must be these keys, each pressed and released.
    fn expect_keys(&self, text: &[u8]) -> Outcome {
        for character in text {
            for pressed in [true, false] {
                match self.events.next().map_err(|_| "no event")? {
                    Event::Key(key) if (key.character, key.pressed) == (*character, pressed) => {}
                    event => {
                        print!("got {event:?} instead of {:?}", *character as char);
                        return Err("the wrong key");
                    }
                }
            }
        }
        Ok(())
    }

    /// Skips what the pointer does until there is something else.
    fn expect_after_pointer(&self, expected: Event) -> Outcome {
        for _ in 0..200 {
            match self.events.next().map_err(|_| "no event")? {
                Event::Pointer(_) => {}
                event => return check(event == expected, "the wrong event after the pointer"),
            }
        }
        Err("an event is missing")
    }
}

fn run(launcher: Handle) -> Outcome {
    let keyboard = Handle(init::KEYBOARD);
    let (service, process) = start_display(launcher, Handle(init::MOUSE), keyboard)?;
    check_titles(service)?;

    // The pictures begin at 540, 363 and at 568, 391.
    let red = open(service, "red", SMALL, RED)?;
    red.expect(Event::Focus(true))?;
    let green = open(service, "green one", SMALL, GREEN)?;
    red.expect(Event::Focus(false))?;
    green.expect(Event::Focus(true))?;
    print!("windows: look at both");
    green.expect_keys(b"ab")?;

    print!("windows: switch");
    // The Alt key belongs to the window in front until Tab is pressed.
    let alt = green.events.next().map_err(|_| "no event")?;
    check(
        matches!(alt, Event::Key(key) if key.code == 0x38),
        "not Alt",
    )?;
    green.expect(Event::Focus(false))?;
    red.expect(Event::Focus(true))?;
    let alt = red.events.next().map_err(|_| "no event")?;
    let is_release = matches!(alt, Event::Key(key) if key.code == 0x38 && !key.pressed);
    check(is_release, "not the release of Alt")?;
    print!("windows: look at red");
    red.expect_keys(b"c")?;

    // On the part of green that can be seen. Green heard nothing until now.
    print!("windows: click on green");
    let at = |buttons| {
        Event::Pointer(PointerEvent {
            present: true,
            buttons,
            x: 192,
            y: 79,
        })
    };
    wait_for(&green, at(LEFT))?;
    green.expect(Event::Focus(true))?;
    red.expect_after_pointer(Event::Focus(false))?;
    green.expect(at(0))?;

    // The title belongs to the service, so nobody hears of the button there.
    print!("windows: move green");
    loop {
        match green.events.next().map_err(|_| "no event")? {
            Event::Pointer(event) => check(event.buttons == 0, "a click on the title")?,
            Event::Key(key) if key.character == b'd' => break,
            _ => return Err("the wrong event while moving"),
        }
    }
    print!("windows: look at the corner");
    wait_for_release(&green, b'd')?;
    green.expect_keys(b"e")?;

    check_focus(service, &green)?;
    let background = check_background(service, &green)?;

    // Pressed on the cross and let go somewhere else, then really clicked.
    print!("windows: nearly close red");
    red.expect_after_pointer(Event::Focus(true))?;
    let size = screen_size(red.display);
    check(size.is_ok(), "it closed too early")?;
    print!("windows: close red");
    while red.events.next().is_ok() {}
    let shown = red.picture.show(Rect::of_size(1, 1));
    check(shown == Err(DisplayError::NoAnswer), "a closed window")?;
    print!("windows: look at the rest");
    // Pressing the cross had brought red to the front.
    green.expect_after_pointer(Event::Focus(false))?;
    green.expect_after_pointer(Event::Focus(true))?;
    green.expect_keys(b"g")?;

    // Only the background is left.
    hide(green.display).map_err(|_| "not hidden")?;
    green.expect(Event::Focus(false))?;
    print!("windows: look at the background");
    wait_for(&background, pointer(LEFT, 1279, 0))?;
    background.expect(pointer(0, 1279, 0))?;
    close(background.display).map_err(|_| "not closed")?;
    drop(background.picture);
    // Another program can have it, once the service has noticed. It has if it
    // answers something that was asked later.
    screen_size(green.display).map_err(|_| "no answer")?;
    let again = connect_background(service).map_err(|_| "no new background")?;

    for handle in [red.display, green.display, again, service] {
        close(handle).map_err(|_| "not closed")?;
    }
    drop((red.picture, green.picture));
    check(wait(process) == Ok(Exited(0)), "the service did not end")
}

fn pointer(buttons: u8, x: i32, y: i32) -> Event {
    Event::Pointer(PointerEvent {
        present: true,
        buttons,
        x,
        y,
    })
}

/// There is one, as large as the screen, and it never gets in the way.
fn check_background(service: Handle, green: &Window) -> Outcome<Window> {
    let display = connect_background(service).map_err(|_| "no background")?;
    let second = connect_background(service);
    check(second == Err(DisplayError::TooMany), "two backgrounds")?;
    let size = screen_size(display);
    check(size == Ok((1280, 800)), "the wrong size of the background")?;
    for size in [(1279, 800), (1280, 799), (100, 100)] {
        let refused = Picture::new(display, size.0, size.1).err();
        check(refused == Some(DisplayError::BadRequest), "a small one")?;
    }
    let (small, _) = memory::create(1000).map_err(|_| "no memory")?;
    let refused = give_picture(display, small, 1280, 800);
    check(
        refused == Err(DisplayError::BadRequest),
        "memory that is too small",
    )?;
    close(small).map_err(|_| "not closed")?;
    let events = Events::new(display).map_err(|_| "no events")?;
    let picture = draw(display, (1280, 800), BACKGROUND_COLOR)?;
    picture.fill(Rect::of_size(1280, 10), RED);
    picture.show_all().map_err(|_| "not shown")?;
    let background = Window {
        display,
        events,
        picture,
    };
    // Green is still in front and hears the keys. A click there changes nothing.
    print!("windows: look behind them");
    green.expect_keys(b"h")?;
    print!("windows: click on the background");
    wait_for(&background, pointer(LEFT, 100, 100))?;
    background.expect(pointer(0, 100, 100))?;
    // On its way there it crossed green, without a button.
    wait_for(green, Event::Pointer(PointerEvent::default()))?;
    print!("windows: type again");
    green.expect_keys(b"i")?;
    Ok(background)
}

fn wait_for(window: &Window, expected: Event) -> Outcome {
    for _ in 0..200 {
        match window.events.next().map_err(|_| "no event")? {
            event if event == expected => return Ok(()),
            Event::Pointer(event) if event.buttons == 0 => {}
            event => {
                print!("got {event:?} before {expected:?}");
                return Err("the wrong event");
            }
        }
    }
    Err("an event is missing")
}

fn wait_for_release(window: &Window, character: u8) -> Outcome {
    let event = window.events.next().map_err(|_| "no event")?;
    let is_right = matches!(event, Event::Key(key) if key.character == character && !key.pressed);
    check(is_right, "the key was not released")
}

/// Only good titles, and only as much space as there is.
fn check_titles(service: Handle) -> Outcome {
    let mut long = [b'a'; 2 + MAX_NAME + 1];
    long[..2].copy_from_slice(&[9, 0]);
    for message in [
        &b"\x09"[..],
        b"\x09\x01",
        b"\x09\x02a",
        b"\x09\x00a\x1b",
        b"a",
        &long,
    ] {
        send(service, message).map_err(|_| "not sent")?;
        let mut answer = [0; 16];
        let answer = receive(service, &mut answer).map_err(|_| "no answer")?;
        check(answer == [1], "a bad title was accepted")?;
    }
    // As large as possible, which leaves only the frame.
    let display = connect(service, "large", false).map_err(|_| "not connected")?;
    let (width, height) = screen_size(display).map_err(|_| "no size")?;
    check((width, height) == (1276, 770), "the wrong largest size")?;
    for size in [(width + 1, 1), (1, height + 1), (1280, 800)] {
        let refused = Picture::new(display, size.0, size.1).err();
        check(refused == Some(DisplayError::BadRequest), "too large")?;
    }
    drop(draw(display, (width, height), BLUE)?);
    print!("windows: look at all of it");
    let events = Events::new(display).map_err(|_| "no events")?;
    loop {
        if let Event::Key(key) = events.next().map_err(|_| "no event")?
            && !key.pressed
        {
            break;
        }
    }
    close(display).map_err(|_| "not closed")
}

/// A program comes to the front by itself only once.
fn check_focus(service: Handle, green: &Window) -> Outcome {
    let blue = open(service, "blue", SMALL, BLUE)?;
    green.expect_after_pointer(Event::Focus(false))?;
    blue.expect(Event::Focus(true))?;
    // Another picture in the same window changes nothing.
    let larger = draw(blue.display, (300, 100), BLUE)?;
    hide(blue.display).map_err(|_| "not hidden")?;
    blue.expect(Event::Focus(false))?;
    green.expect(Event::Focus(true))?;
    let again = draw(blue.display, SMALL, BLUE)?;
    // Nor does one in a window that is behind another.
    let behind = draw(blue.display, (300, 100), BLUE)?;
    print!("windows: type");
    green.expect_keys(b"f")?;
    drop((larger, again, behind));
    close(blue.display).map_err(|_| "not closed")
}
