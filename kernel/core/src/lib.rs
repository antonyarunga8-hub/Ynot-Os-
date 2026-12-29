//! Architecture-independent kernel logic.
//!
//! Nothing here touches hardware, so all of it is unit tested on the host.
#![cfg_attr(not(test), no_std)]

pub mod cmdline;
pub mod console;
mod font;
pub mod frames;
pub mod heap;
pub mod sync;
