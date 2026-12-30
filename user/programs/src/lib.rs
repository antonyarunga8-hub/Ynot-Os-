//! Shared by the test programs `isolation` and `attack`.
#![no_std]

/// A long calculation whose state lives in registers. The result is wrong if
/// an interrupt or a switch between programs changes any of them.
pub fn churn(seed: u64) -> u32 {
    let mut v = [seed, !seed, seed ^ 0x5555, seed << 7, seed >> 3, seed + 99];
    for round in 0..100_000u64 {
        for i in 0..v.len() {
            let other = v[(i + 1) % v.len()];
            v[i] = v[i]
                .rotate_left(13)
                .wrapping_mul(5)
                .wrapping_add(other ^ round);
        }
    }
    v.iter().fold(0, |a, b| a ^ b) as u32
}
