//! Lets one program at a time write text on the screen.

use crate::log;
use crate::process::Endpoint;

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
        // Drawing holds a lock, so it is done in parts that are not too long.
        for line in text.split_inclusive(|b| *b == b'\n') {
            log::draw(line);
        }
    }
    if taken {
        log::reclaim_screen();
    }
}
