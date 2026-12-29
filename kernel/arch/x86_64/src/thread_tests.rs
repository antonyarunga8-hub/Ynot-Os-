//! Checks that threads really are preempted, isolated and cleaned up.

use crate::sync::KernelLock;
use crate::thread::{self, JoinHandle, OutOfMemory};
use crate::{heap, interrupts, memory};
use alloc::sync::Arc;
use alloc::vec::Vec;
use core::hint::black_box;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

type Outcome = Result<(), &'static str>;

fn start(work: impl FnOnce() + Send + 'static) -> Result<JoinHandle, &'static str> {
    thread::spawn("test", work).map_err(|OutOfMemory| "out of memory")
}

/// A long calculation whose state lives in registers. A context switch that
/// lost or mixed up any of them would change the result.
fn churn(seed: u64, rounds: u32) -> u64 {
    let mut v = [
        seed,
        !seed,
        seed ^ 0x5555,
        seed << 7,
        seed >> 3,
        seed * 3 + 1,
    ];
    for round in 0..rounds as u64 {
        for i in 0..v.len() {
            let other = v[(i + 1) % v.len()];
            v[i] = v[i]
                .rotate_left(13)
                .wrapping_mul(5)
                .wrapping_add(other ^ round);
        }
    }
    v.iter().fold(0, |a, b| a ^ b)
}

/// Threads that never give up the processor must still all make progress.
fn preemption() -> Outcome {
    // The threads stop by themselves in the end, so that a kernel which never
    // preempts them reports a failure instead of hanging.
    let deadline = interrupts::ticks() + 500;
    let stop = Arc::new(AtomicBool::new(false));
    let counters: Arc<[AtomicU64; 3]> = Arc::default();
    let mut threads = Vec::new();
    for i in 0..3 {
        let (stop, counters) = (stop.clone(), counters.clone());
        threads.push(start(move || {
            while !stop.load(Ordering::Relaxed) && interrupts::ticks() < deadline {
                counters[i].fetch_add(1, Ordering::Relaxed);
            }
        })?);
    }
    let started = || counters.iter().all(|c| c.load(Ordering::Relaxed) > 0);
    while !started() && interrupts::ticks() < deadline {
        thread::sleep(1);
    }
    let all_ran = started();
    stop.store(true, Ordering::Relaxed);
    threads.into_iter().for_each(JoinHandle::join);
    if all_ran {
        Ok(())
    } else {
        Err("a thread was starved")
    }
}

/// Long enough for several threads to be preempted many times.
const TEST_TICKS: u64 = 20;

fn registers() -> Outcome {
    const ROUNDS: u32 = 20_000;
    let deadline = interrupts::ticks() + TEST_TICKS;
    let failed = Arc::new(AtomicBool::new(false));
    let mut threads = Vec::new();
    for seed in 1..=4u64 {
        let failed = failed.clone();
        // Calculated once here, so that a consistent error is noticed too.
        let expected = churn(seed, ROUNDS);
        threads.push(start(move || {
            while interrupts::ticks() < deadline {
                if churn(black_box(seed), ROUNDS) != expected {
                    failed.store(true, Ordering::Relaxed);
                }
            }
        })?);
    }
    threads.into_iter().for_each(JoinHandle::join);
    if failed.load(Ordering::Relaxed) {
        Err("registers were not preserved")
    } else {
        Ok(())
    }
}

/// A read, a long pause and a write: preemption in between would lose updates.
fn exclusion() -> Outcome {
    let deadline = interrupts::ticks() + TEST_TICKS;
    let total = Arc::new(KernelLock::new(0u64));
    let expected = Arc::new(AtomicU64::new(0));
    let mut threads = Vec::new();
    for seed in 0..3 {
        let (total, expected) = (total.clone(), expected.clone());
        threads.push(start(move || {
            while interrupts::ticks() < deadline {
                let mut total = total.lock();
                let value = *total;
                black_box(churn(seed, 300));
                *total = value + 1;
                expected.fetch_add(1, Ordering::Relaxed);
            }
        })?);
    }
    threads.into_iter().for_each(JoinHandle::join);
    let total = *total.lock();
    if total > 0 && total == expected.load(Ordering::Relaxed) {
        Ok(())
    } else {
        Err("a lock did not exclude")
    }
}

fn sleeping() -> Outcome {
    let before = interrupts::ticks();
    thread::sleep(5);
    if interrupts::ticks() - before >= 5 {
        Ok(())
    } else {
        Err("sleep was too short")
    }
}

/// Waits until only the permanent threads exist and the reaper has released
/// everything else. Call this before measuring, too: a thread that finished
/// earlier may not have been released yet.
pub fn settle() -> Outcome {
    let deadline = interrupts::ticks() + 500;
    while thread::count() != thread::PERMANENT {
        if interrupts::ticks() > deadline {
            return Err("exited threads were not removed");
        }
        thread::sleep(1);
    }
    // The last stack is released just after its thread leaves the table.
    thread::sleep(2);
    Ok(())
}

pub fn run() -> Outcome {
    preemption()?;
    registers()?;
    exclusion()?;
    sleeping()?;
    settle()?;
    // By now the page tables for the stacks exist, so another round must
    // return every frame it takes.
    let before = memory::stats();
    preemption()?;
    settle()?;
    if memory::stats() == before {
        Ok(())
    } else {
        Err("memory leaked")
    }
}

/// Waves of short-lived threads that allocate, sleep, yield and compute.
#[cfg_attr(not(feature = "fault-injection"), allow(dead_code))]
pub fn stress() -> Result<u64, &'static str> {
    const WAVES: u64 = 10;
    const PER_WAVE: u64 = 40;
    settle()?;
    let sum = Arc::new(KernelLock::new(0u64));
    for wave in 0..WAVES {
        let mut running = Vec::new();
        for n in 0..PER_WAVE {
            let sum = sum.clone();
            let id = wave * PER_WAVE + n;
            running.push(start(move || {
                let data: Vec<u64> = (0..100 + id * 7 % 900).map(|i| i ^ id).collect();
                match id % 4 {
                    0 => thread::sleep(id % 5),
                    1 => thread::yield_now(),
                    2 => drop(black_box(churn(id, 2_000))),
                    _ => {}
                }
                if data.iter().enumerate().all(|(i, v)| *v == i as u64 ^ id) {
                    *sum.lock() += id;
                }
            })?);
        }
        running.into_iter().for_each(JoinHandle::join);
    }
    settle()?;
    heap::verify().map_err(|_| "the heap was damaged")?;
    let count = WAVES * PER_WAVE;
    if *sum.lock() == count * (count - 1) / 2 {
        Ok(count)
    } else {
        Err("a thread's memory was changed by another")
    }
}
