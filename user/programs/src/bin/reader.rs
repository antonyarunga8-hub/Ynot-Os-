//! Reads every file in the directory it is given, several times, and checks the
//! contents. Runs beside others like it. Only in a test image.
#![no_std]
#![no_main]

use ynot_programs::check_files;
use ynot_user::{Handle, print};

ynot_user::program!(main);

fn main(directory: Option<Handle>) -> u32 {
    let Some(directory) = directory else {
        return 1;
    };
    for _ in 0..3 {
        if let Err(problem) = check_files(directory) {
            print!("STORAGE FAILED: {problem}");
            return 2;
        }
    }
    0
}
