//! Replaces `init` in a test image. Reads the mouse directly, then through the
//! display service, well and badly. `tools/ynot.py` moves the mouse after each
//! "pointing:" in the log, and checks the pixels on the screen.
#![no_std]
#![no_main]

use ynot_programs::{no_device, start_display};
use ynot_user::abi::Error;
use ynot_user::abi::ExitStatus::Exited;
use ynot_user::abi::devices::buttons::{LEFT, MIDDLE, RIGHT};
use ynot_user::abi::devices::{MouseEvent, init};
use ynot_user::abi::display::{Event, PointerEvent, Rect};
use ynot_user::devices::{read_key, read_mouse};
use ynot_user::display::{Events, Picture, connect, hide, screen_size};
use ynot_user::{Handle, channel, close, poll_for, print, receive, send, send_handle, wait};

ynot_user::program!(main);

const MOUSE: Handle = Handle(init::MOUSE);
const RED: u32 = 0xFF_00_00;
const GREEN: u32 = 0x00_FF_00;
const BLUE: u32 = 0x00_00_FF;
const GONE: PointerEvent = PointerEvent {
    present: false,
    buttons: 0,
    x: 0,
    y: 0,
};

type Outcome<T = ()> = Result<T, &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    match check_mouse().and_then(|()| check_service(launcher)) {
        Ok(()) => {
            print!("pointing test passed");
            0
        }
        Err(problem) => {
            print!("POINTING FAILED: {problem}");
            2
        }
    }
}

fn check(good: bool, problem: &'static str) -> Outcome {
    if good { Ok(()) } else { Err(problem) }
}

/// Waits until the outside has done something, and pressed a key after it.
fn wait_for_key() -> Outcome {
    loop {
        let key = read_key(Handle(init::KEYBOARD)).map_err(|_| "no keyboard")?;
        if key.pressed {
            return check(key.character == b'x', "the wrong key arrived");
        }
    }
}

/// Reads until the movements add up. Returns the last event and their number.
fn read_until(x: i32, y: i32) -> Outcome<(MouseEvent, u32)> {
    let mut left = (x, y);
    for count in 1..1000 {
        let event = read_mouse(MOUSE).map_err(|_| "no mouse")?;
        left = (left.0 - event.x as i32, left.1 - event.y as i32);
        if left == (0, 0) {
            return Ok((event, count));
        }
    }
    Err("the movements do not add up")
}

fn check_mouse() -> Outcome {
    print!("pointing: move");
    let (last, _) = read_until(30, -20)?;
    check(last.buttons == 0, "a button was pressed")?;

    print!("pointing: click");
    for expected in [LEFT, LEFT | RIGHT, RIGHT, 0, MIDDLE, 0] {
        let event = read_mouse(MOUSE).map_err(|_| "no mouse")?;
        check((event.x, event.y) == (0, 0), "a click moved")?;
        check(event.buttons == expected, "the wrong button")?;
    }

    // Far more than fits, while nobody reads. Nothing may be lost but clicks.
    print!("pointing: do much");
    wait_for_key()?;
    let mut sum = (0, 0);
    let mut last = MouseEvent::default();
    let mut count = 0;
    while poll_for(&[MOUSE], 200) == Ok(1) {
        last = read_mouse(MOUSE).map_err(|_| "no mouse")?;
        sum = (sum.0 + last.x as i32, sum.1 + last.y as i32);
        count += 1;
    }
    check(sum == (400, -240), "movement was lost")?;
    check(last.buttons == RIGHT, "the last button is wrong")?;
    check((10..=24).contains(&count), "movements were not added up")?;
    print!("pointing: let go");
    let event = read_mouse(MOUSE).map_err(|_| "no mouse")?;
    check(event.buttons == 0, "a button is stuck")
}

struct Client {
    display: Handle,
    events: Events,
    picture: Picture,
}

fn client(service: Handle, width: u32, height: u32, color: u32) -> Outcome<Client> {
    let display = connect(service, "picture", false).map_err(|_| "not connected")?;
    let events = Events::new(display).map_err(|_| "no pointer")?;
    let picture = Picture::new(display, width, height).map_err(|_| "no picture")?;
    picture.fill(Rect::of_size(width, height), color);
    picture.show_all().map_err(|_| "not shown")?;
    Ok(Client {
        display,
        events,
        picture,
    })
}

fn at(x: i32, y: i32, buttons: u8) -> PointerEvent {
    PointerEvent {
        present: true,
        buttons,
        x,
        y,
    }
}

impl Client {
    fn next(&self) -> Outcome<PointerEvent> {
        loop {
            // The test of windows is about the rest.
            if let Event::Pointer(event) = self.events.next().map_err(|_| "no event")? {
                return Ok(event);
            }
        }
    }

    /// The very next event must be this one.
    fn expect(&self, expected: PointerEvent) -> Outcome {
        let event = self.next()?;
        if event == expected {
            return Ok(());
        }
        print!("got {event:?} instead of {expected:?}");
        Err("the wrong event")
    }

    /// Movements inside the picture can come before this one.
    fn expect_soon(&self, expected: PointerEvent) -> Outcome {
        for _ in 0..200 {
            let event = self.next()?;
            if event == expected {
                return Ok(());
            }
            let is_held = event.buttons != 0;
            if !event.present || event.buttons != expected.buttons && !is_held {
                print!("got {event:?} before {expected:?}");
                return Err("an event too many");
            }
        }
        Err("an event is missing")
    }

    /// Movements inside can come before the pointer leaves.
    fn expect_soon_gone(&self) -> Outcome {
        for _ in 0..200 {
            if self.next()? == GONE {
                return Ok(());
            }
        }
        Err("the pointer did not leave")
    }

    fn leave(self) -> Outcome {
        close(self.events.channel()).map_err(|_| "not closed")?;
        close(self.display).map_err(|_| "not closed")
    }
}

fn check_service(launcher: Handle) -> Outcome {
    let (service, process) = start_display(launcher, MOUSE, no_device()?)?;
    let idle = connect(service, "picture", false).map_err(|_| "not connected")?;
    screen_size(idle).map_err(|_| "no size")?;
    // From the middle to the corner. The text must stay.
    print!("pointing: move without pictures");
    wait_for_key()?;
    // Would not appear if a pointer had taken the screen.
    print!("pointing: look at the text");
    wait_for_key()?;

    // Red from 540, 363 to 740, 463. Green in front, from 618, 411 to 718, 471.
    let red = client(service, 200, 100, RED)?;
    let green = client(service, 100, 60, GREEN)?;
    print!("pointing: to red");
    red.expect_soon(at(10, 10, 0))?;
    print!("pointing: look at red");
    wait_for_key()?;
    print!("pointing: to green");
    red.expect_soon_gone()?;
    green.expect_soon(at(10, 10, 0))?;

    print!("pointing: drag");
    green.expect_soon(at(-190, 10, LEFT))?;
    print!("pointing: look at the drag");
    wait_for_key()?;
    print!("pointing: drop");
    green.expect(at(-190, 10, 0))?;
    green.expect(GONE)?;
    print!("pointing: back to red");
    // It heard nothing of the drag across it, or this would not come next.
    red.expect_soon(at(10, 58, 0))?;

    // Something comes in front without any movement, and goes again.
    let blue = client(service, 300, 200, BLUE)?;
    red.expect(GONE)?;
    blue.expect(at(4, 52, 0))?;
    hide(blue.display).map_err(|_| "not hidden")?;
    blue.expect(GONE)?;
    red.expect(at(10, 58, 0))?;
    blue.leave()?;

    // The picture goes while a button is pressed on it.
    print!("pointing: press");
    red.expect(at(10, 58, LEFT))?;
    hide(red.display).map_err(|_| "not hidden")?;
    red.expect(GONE)?;
    print!("pointing: carry to green");
    // Only the release gives it to green.
    green.expect(at(10, 10, 0))?;

    check_rudeness(service, &green)?;
    drop(red.picture);
    drop(green.picture);
    for handle in [red.display, green.display, idle, service] {
        close(handle).map_err(|_| "not closed")?;
    }
    check(wait(process) == Ok(Exited(0)), "the service did not end")
}

/// Clients that ask in the wrong way lose their channel, and nothing else.
fn check_rudeness(service: Handle, green: &Client) -> Outcome {
    let display = connect(service, "picture", false).map_err(|_| "not connected")?;
    let open = || Events::new(display).map_err(|_| "no pointer");
    let is_closed = |events: &Events| {
        receive(events.channel(), &mut [0; 16]).map(<[u8]>::len) == Err(Error::Closed)
    };
    let twice = open()?;
    for _ in 0..2 {
        send(twice.channel(), b"").map_err(|_| "not sent")?;
    }
    check(is_closed(&twice), "a client asked twice")?;
    let wordy = open()?;
    send(wordy.channel(), b"please").map_err(|_| "not sent")?;
    check(is_closed(&wordy), "a client asked with words")?;
    let generous = open()?;
    let (ours, theirs) = channel().map_err(|_| "no channel")?;
    send_handle(generous.channel(), b"", theirs).map_err(|_| "not sent")?;
    check(is_closed(&generous), "a client sent a handle")?;
    let kept = receive(ours, &mut [0; 1]) != Err(Error::Closed);
    check(!kept, "a handle was kept")?;
    let first = open()?;
    let _second = open()?;
    check(is_closed(&first), "two channels at once")?;

    close(display).map_err(|_| "not closed")?;

    // Green does not ask for a long time, and then hears only what matters.
    print!("pointing: do much on green");
    wait_for_key()?;
    let other = connect(service, "picture", false).map_err(|_| "the service is stuck")?;
    screen_size(other).map_err(|_| "the service is stuck")?;
    close(other).map_err(|_| "not closed")?;
    let mut count = 1;
    while green.next()? != at(50, 40, RIGHT) {
        count += 1;
        check(count < 40, "too many events were kept")?;
    }
    check(count > 25, "clicks were lost too early")?;
    print!("pointing: stop");
    green.expect(at(50, 40, 0))
}
