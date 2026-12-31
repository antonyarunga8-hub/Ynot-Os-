//! Replaces `init` in a test image. Uses the display driver and the display
//! service well and badly. After each "look" in the log, `tools/ynot.py` checks
//! the pixels on the screen, and then presses a key.
#![no_std]
#![no_main]

use ynot_user::abi::Error;
use ynot_user::abi::ExitStatus::Exited;
use ynot_user::abi::devices::init;
use ynot_user::abi::display::{CONNECT, DisplayError, Rect};
use ynot_user::devices::read_key;
use ynot_user::display::{Picture, connect, give_picture, hide, screen_size, show};
use ynot_user::memory::create;
use ynot_user::{Handle, channel, close, print, receive, send, send_handle, start, wait};

ynot_user::program!(main);

const RED: u32 = 0xFF_00_00;
const GREEN: u32 = 0x00_FF_00;
const BLUE: u32 = 0x00_00_FF;
const BAD: Result<(), DisplayError> = Err(DisplayError::BadRequest);

type Outcome = Result<(), &'static str>;

fn main(launcher: Option<Handle>) -> u32 {
    let Some(launcher) = launcher else {
        return 1;
    };
    let device = Handle(init::DISPLAY);
    match check_driver(device).and_then(|()| check_service(launcher, device)) {
        Ok(()) => {
            print!("drawing test passed");
            0
        }
        Err(problem) => {
            print!("DRAWING FAILED: {problem}");
            2
        }
    }
}

fn check(good: bool, problem: &'static str) -> Outcome {
    if good { Ok(()) } else { Err(problem) }
}

/// Lets the outside look at the screen.
fn look(what: &str) -> Outcome {
    print!("look: {what}");
    loop {
        let key = read_key(Handle(init::KEYBOARD)).map_err(|_| "no keyboard")?;
        if key.pressed {
            return Ok(());
        }
    }
}

fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// None of these is inside a picture of this size.
fn outside(width: u32, height: u32) -> [Rect; 6] {
    [
        rect(0, 0, width + 1, 1),
        rect(1, 0, width, 1),
        rect(0, height, 1, 1),
        rect(u32::MAX, 0, 2, 1),
        rect(0, 1, 1, u32::MAX),
        rect(u32::MAX, u32::MAX, u32::MAX, u32::MAX),
    ]
}

/// Neither are these the size of anything.
const HUGE: [(u32, u32); 4] = [
    (u32::MAX, u32::MAX),
    (1 << 31, 1 << 31),
    (1 << 16, 1 << 16),
    (0, u32::MAX),
];

fn raw(display: Handle, message: &[u8]) -> Result<u8, &'static str> {
    send(display, message).map_err(|_| "a message was not sent")?;
    let mut answer = [0; 16];
    let answer = receive(display, &mut answer).map_err(|_| "no answer")?;
    answer.first().copied().ok_or("an empty answer")
}

fn check_nonsense(display: Handle) -> Outcome {
    for message in [&b""[..], b"\x01", b"\x02\0\0", &[7; 17], &[0; 40]] {
        check(raw(display, message)? == 1, "nonsense was accepted")?;
    }
    Ok(())
}

fn check_driver(device: Handle) -> Outcome {
    let (width, height) = screen_size(device).map_err(|_| "no screen")?;
    let pixels = width as usize * height as usize;
    let (memory, whole) = create(pixels).map_err(|_| "no memory")?;
    check(
        show(device, rect(0, 0, 1, 1)) == BAD,
        "shown without a picture",
    )?;
    let (small, _) = create(1).map_err(|_| "no memory")?;
    check(
        give_picture(device, small, width, height) == BAD,
        "small memory for a large picture",
    )?;
    for (width, height) in HUGE.into_iter().chain([(width - 1, height)]) {
        let given = give_picture(device, memory, width, height);
        check(given == BAD, "a picture of the wrong size")?;
    }
    check_nonsense(device)?;
    // A handle where none belongs, or of the wrong kind.
    let (ours, theirs) = channel().map_err(|_| "no channel")?;
    send_handle(device, &[0], theirs).map_err(|_| "not sent")?;
    receive(device, &mut [0; 16]).map_err(|_| "no answer")?;
    check(
        receive(ours, &mut [0; 1]) == Err(Error::Closed),
        "a handle was kept",
    )?;

    whole.fill(0, pixels, RED);
    give_picture(device, memory, width, height).map_err(|_| "a good picture was refused")?;
    for part in outside(width, height) {
        check(show(device, part) == BAD, "a part outside the screen")?;
    }
    look("text")?;
    // Only this part, although all of the memory is red.
    let part = rect(0, height / 2, width, height / 2);
    show(device, part).map_err(|_| "a part was not shown")?;
    look("red half")?;
    // This must appear once the text is back, and not before.
    print!("written while covered");
    look("still red half")?;
    hide(device).map_err(|_| "a picture was not hidden")?;
    look("text again")
}

fn picture(service: Handle, width: u32, height: u32, color: u32) -> Result<Picture, &'static str> {
    let display = connect(service).map_err(|_| "not connected")?;
    let picture = Picture::new(display, width, height).map_err(|_| "a picture was refused")?;
    picture.fill(rect(0, 0, width, height), color);
    picture.show_all().map_err(|_| "a picture was not shown")?;
    Ok(picture)
}

fn check_service(launcher: Handle, device: Handle) -> Outcome {
    let (service, theirs) = channel().map_err(|_| "no channel")?;
    let process = start(launcher, "display", Some(theirs)).map_err(|_| "no service")?;
    for device in [device, Handle(init::MOUSE)] {
        send_handle(service, b"", device).map_err(|_| "no service")?;
    }

    let display = connect(service).map_err(|_| "not connected")?;
    let (width, height) = screen_size(display).map_err(|_| "no size")?;
    check(raw(service, b"x")? == 1, "nonsense connected")?;
    check(raw(display, &CONNECT)? == 1, "a client connected others")?;
    check_nonsense(display)?;
    let (memory, _) = create(100 * 100).map_err(|_| "no memory")?;
    for (width, height) in
        HUGE.into_iter()
            .chain([(100, 200), (0, 0), (0, 5), (width + 1, 1), (1, height + 1)])
    {
        let given = give_picture(display, memory, width, height);
        check(given == BAD, "a picture of the wrong size")?;
    }
    check(
        show(display, rect(0, 0, 1, 1)) == BAD,
        "shown without a picture",
    )?;
    look("text, without pictures")?;

    // One in front of the other.
    let red = picture(service, 200, 100, RED)?;
    let green = picture(service, 100, 60, GREEN)?;
    look("green on red")?;
    // Changed at the back, where the other one covers it, and at the edge.
    red.fill(rect(0, 0, 200, 100), BLUE);
    red.show(rect(0, 0, 150, 100)).map_err(|_| "not shown")?;
    for part in outside(200, 100) {
        check(red.show(part) == Err(DisplayError::BadRequest), "outside")?;
    }
    look("green on blue and red")?;
    // The one in front goes.
    close(green.channel()).map_err(|_| "not closed")?;
    drop(green);
    // Waits until the service has seen it.
    screen_size(display).map_err(|_| "no size")?;
    look("blue alone")?;
    close(red.channel()).map_err(|_| "not closed")?;
    screen_size(display).map_err(|_| "no size")?;
    look("text after pictures")?;

    check_clients(service, display)?;
    close(display).map_err(|_| "not closed")?;
    close(service).map_err(|_| "not closed")?;
    check(wait(process) == Ok(Exited(0)), "the service did not end")
}

/// More clients than fit, and one that does not take its answers.
fn check_clients(service: Handle, display: Handle) -> Outcome {
    let mut clients = [display; 15];
    for client in &mut clients {
        *client = connect(service).map_err(|_| "too few clients")?;
    }
    check(
        connect(service) == Err(DisplayError::TooMany),
        "too many clients",
    )?;
    let rude = clients[0];
    let mut sent = 0;
    while send(rude, &[0]).is_ok() {
        sent += 1;
        check(sent < 100, "a client that does not read was kept")?;
    }
    screen_size(display).map_err(|_| "others were disturbed")?;
    for client in clients {
        close(client).map_err(|_| "not closed")?;
    }
    screen_size(display).map_err(|_| "no size")?;
    let again = connect(service).map_err(|_| "no client could follow")?;
    close(again).map_err(|_| "not closed")
}
