//! Counts prime numbers until it is stopped, and reports every thousandth.
#![no_std]
#![no_main]

use ynot_user::{Handle, Line, send};

ynot_user::program!(main);

fn is_prime(number: u64) -> bool {
    let mut divisor = 2;
    while divisor * divisor <= number {
        if number.is_multiple_of(divisor) {
            return false;
        }
        divisor += 1;
    }
    number > 1
}

fn main(output: Option<Handle>) -> u32 {
    let Some(output) = output else {
        return 1;
    };
    let mut count = 0u64;
    for number in 2.. {
        if is_prime(number) {
            count += 1;
            if count.is_multiple_of(1000) {
                let line = Line::new(format_args!("{count} primes up to {number}"));
                if send(output, line.as_bytes()).is_err() {
                    return 0;
                }
            }
        }
    }
    0
}
