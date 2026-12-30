//! Lets one program at a time write text on the screen.

use crate::log;
use crate::process::Endpoint;

/// Shorter than a row on any screen that is worth using.
const MAX_PART: usize = 64;

/// Draws what arrives until the other end closes. Without a screen, it closes
/// the channel at once.
pub fn serve(client: Endpoint) {
    if !log::has_screen() {
        return;
    }
    let mut taken = false;
    while let Ok(text) = client.receive(ynot_abi::MAX_MESSAGE) {
        if !taken {
            log::lend_screen();
            taken = true;
        }
        // No other thread can run during a part, and scrolling is slow. A part
        // scrolls at most twice: where it wraps, and where it ends.
        for line in text.split_inclusive(|b| *b == b'\n') {
            line.chunks(MAX_PART).for_each(log::draw);
        }
    }
    if taken {
        log::reclaim_screen();
    }
}
