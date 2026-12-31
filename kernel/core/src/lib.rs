//! Architecture-independent kernel logic.
//!
//! Nothing here touches hardware, so all of it is unit tested on the host.
#![cfg_attr(not(test), no_std)]

extern crate alloc;

pub mod acpi;
pub mod archive;
pub mod channel;
pub mod cmdline;
pub mod console;
mod font;
pub mod frames;
pub mod handles;
pub mod heap;
pub mod keyboard;
pub mod mouse;
pub mod name;
pub mod pci;
pub mod scheduler;
pub mod sync;
