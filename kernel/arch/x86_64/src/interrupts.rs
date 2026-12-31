//! Local interrupt controller (APIC) and the periodic timer.

use crate::cpu::{self, Processor, in8, out8};
use crate::devices::DRIVERS;
use crate::{paging, ps2, thread};
use core::fmt;
use core::sync::atomic::{AtomicU64, Ordering};
use ynot_x86_paging::MapError;

pub const TICKS_PER_SECOND: u32 = 100;

/// The legacy controllers are masked, but can still raise spurious interrupts.
const LEGACY_FIRST: u8 = 0x20;
const LEGACY_LAST: u8 = 0x2F;
const TIMER: u8 = 0x30;
/// For the keyboard and the mouse, which share a controller.
pub const PS2: u8 = 0x31;
/// The first of the vectors for the drivers in [`DRIVERS`].
pub const FIRST_PCI: u8 = 0x32;
const SPURIOUS: u8 = 0xFF;

const APIC_BASE_MSR: u32 = 0x1B;
const APIC_ENABLE: u64 = 1 << 11;
const X2APIC_ENABLE: u64 = 1 << 10;

// Register offsets in the memory-mapped layout.
const IDENTIFIER: u32 = 0x20;
const TASK_PRIORITY: u32 = 0x80;
const END_OF_INTERRUPT: u32 = 0xB0;
const SPURIOUS_VECTOR: u32 = 0xF0;
const LVT_TIMER: u32 = 0x320;
const LVT_LINT0: u32 = 0x350;
const LVT_ERROR: u32 = 0x370;
const INITIAL_COUNT: u32 = 0x380;
const CURRENT_COUNT: u32 = 0x390;
const DIVIDE: u32 = 0x3E0;

const MASKED: u32 = 1 << 16;
const PERIODIC: u32 = 1 << 17;
const DIVIDE_BY_16: u32 = 0b0011;

static TICKS: AtomicU64 = AtomicU64::new(0);

/// How to reach the controller: [`ABSENT`], [`X2APIC`], or the virtual address
/// of its registers. An atomic, so that handlers never need a lock.
static ACCESS: AtomicU64 = AtomicU64::new(ABSENT);
const ABSENT: u64 = 0;
const X2APIC: u64 = 1;

pub enum TimerError {
    NoController,
    Mapping(MapError),
    NoReferenceClock,
    NotCounting,
    NoInterrupts,
    WrongRate(u32),
}

impl fmt::Display for TimerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoController => f.write_str("the processor has no local APIC"),
            Self::Mapping(error) => write!(f, "mapping the APIC failed: {error:?}"),
            Self::NoReferenceClock => f.write_str("the legacy timer does not respond"),
            Self::NotCounting => f.write_str("the APIC timer is not counting"),
            Self::NoInterrupts => f.write_str("no timer interrupts arrived"),
            Self::WrongRate(ms) => write!(f, "10 ticks took {ms} ms"),
        }
    }
}

pub struct Timer {
    mode: &'static str,
    counts_per_tick: u32,
}

impl fmt::Display for Timer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} at {TICKS_PER_SECOND} Hz ({} counts per tick)",
            self.mode, self.counts_per_tick
        )
    }
}

fn read(register: u32) -> u32 {
    match ACCESS.load(Ordering::Relaxed) {
        ABSENT => 0,
        X2APIC => cpu::read_msr(0x800 + (register >> 4)) as u32,
        // SAFETY: `init` mapped this page of registers for the life of the
        // kernel, and every register constant lies inside it.
        base => unsafe { ((base + register as u64) as *const u32).read_volatile() },
    }
}

fn write(register: u32, value: u32) {
    match ACCESS.load(Ordering::Relaxed) {
        ABSENT => {}
        // SAFETY: APIC registers control interrupts, not memory access.
        X2APIC => unsafe { cpu::write_msr(0x800 + (register >> 4), value as u64) },
        // SAFETY: as for `read`.
        base => unsafe { ((base + register as u64) as *mut u32).write_volatile(value) },
    }
}

/// This processor's address as a target for interrupts.
pub fn apic_id() -> u8 {
    let register = read(IDENTIFIER);
    // The boot processor of any machine we support fits in eight bits.
    match ACCESS.load(Ordering::Relaxed) {
        X2APIC => register as u8,
        _ => (register >> 24) as u8,
    }
}

/// Where a device writes to interrupt this processor directly.
pub fn message_address() -> u32 {
    0xFEE0_0000 | (apic_id() as u32) << 12
}

/// Handles an interrupt. Returns `false` if nothing should have raised it.
/// Runs with interrupts masked. Must not allocate, and may take only an
/// `InterruptLock`.
pub fn handle(vector: u64) -> bool {
    const FIRST: u64 = LEGACY_FIRST as u64;
    const LAST: u64 = LEGACY_LAST as u64;
    match vector {
        v if v == TIMER as u64 => {
            let now = TICKS.fetch_add(1, Ordering::Relaxed) + 1;
            // First, because the tick may switch to another thread.
            write(END_OF_INTERRUPT, 0);
            thread::on_tick(now);
            true
        }
        v if v >= PS2 as u64 && v < FIRST_PCI as u64 + DRIVERS.len() as u64 => {
            match v.checked_sub(FIRST_PCI as u64) {
                Some(index) => (DRIVERS[index as usize].on_interrupt)(),
                None => ps2::on_interrupt(),
            }
            write(END_OF_INTERRUPT, 0);
            // Whoever was waiting for the device can run at once.
            thread::preempt();
            true
        }
        // Spurious interrupts must not be acknowledged.
        FIRST..=LAST => true,
        v => v == SPURIOUS as u64,
    }
}

pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Moves the legacy controllers away from the exception vectors and masks them.
fn disable_legacy_controllers() {
    const SEQUENCE: [(u16, u8); 10] = [
        (0x20, 0x11), // begin initialisation
        (0xA0, 0x11),
        (0x21, LEGACY_FIRST),
        (0xA1, LEGACY_FIRST + 8),
        (0x21, 4), // cascade wiring
        (0xA1, 2),
        (0x21, 1), // 8086 mode
        (0xA1, 1),
        (0x21, 0xFF), // mask everything
        (0xA1, 0xFF),
    ];
    for (port, value) in SEQUENCE {
        // SAFETY: these are the architectural ports of the legacy controllers.
        // Writing to the unused port 0x80 gives old hardware time to settle.
        unsafe {
            out8(port, value);
            out8(0x80, 0);
        }
    }
}

/// Waits 10 ms by the legacy timer, whose frequency is fixed by design.
fn wait_10_ms() -> Result<(), TimerError> {
    const COUNT: u16 = (1_193_182u32 / 100) as u16;
    const MAX_POLLS: u32 = 50_000_000;
    // SAFETY: programs channel 2 of the legacy timer, which only drives the PC
    // speaker, with the speaker itself disconnected.
    unsafe {
        out8(0x61, in8(0x61) & !0b10 | 0b01);
        out8(0x43, 0b1011_0000); // channel 2, count down once
        out8(0x42, COUNT as u8);
        out8(0x42, (COUNT >> 8) as u8);
        for _ in 0..MAX_POLLS {
            if in8(0x61) & 1 << 5 != 0 {
                return Ok(());
            }
        }
    }
    Err(TimerError::NoReferenceClock)
}

/// Starts the periodic timer. Interrupts stay masked until [`self_test`].
///
/// # Safety
/// Must be called once, after exception handling and paging are initialised.
pub unsafe fn init(processor: &Processor) -> Result<Timer, TimerError> {
    if !processor.has_apic {
        return Err(TimerError::NoController);
    }
    disable_legacy_controllers();
    let base = cpu::read_msr(APIC_BASE_MSR);
    let mode = if processor.has_x2apic {
        // SAFETY: x2APIC replaces the memory-mapped registers, which nothing
        // uses. The two steps are required when starting from a disabled APIC.
        unsafe {
            cpu::write_msr(APIC_BASE_MSR, base | APIC_ENABLE);
            cpu::write_msr(APIC_BASE_MSR, base | APIC_ENABLE | X2APIC_ENABLE);
        }
        ACCESS.store(X2APIC, Ordering::Relaxed);
        "x2APIC timer"
    } else {
        // SAFETY: this register holds the physical address of the APIC, whose
        // registers nothing else maps.
        let registers = unsafe {
            cpu::write_msr(APIC_BASE_MSR, base | APIC_ENABLE);
            paging::map_device(base & 0x000F_FFFF_FFFF_F000).map_err(TimerError::Mapping)?
        };
        ACCESS.store(registers, Ordering::Relaxed);
        "xAPIC timer"
    };

    for register in [LVT_TIMER, LVT_LINT0, LVT_ERROR] {
        write(register, MASKED);
    }
    write(TASK_PRIORITY, 0);
    write(SPURIOUS_VECTOR, 1 << 8 | SPURIOUS as u32);
    write(DIVIDE, DIVIDE_BY_16);

    // Outside delays can only make a sample too long, so the shortest is best.
    let mut counts_per_tick = u32::MAX;
    for _ in 0..5 {
        write(INITIAL_COUNT, u32::MAX);
        wait_10_ms()?;
        counts_per_tick = counts_per_tick.min(u32::MAX - read(CURRENT_COUNT));
    }
    if counts_per_tick < 100 {
        return Err(TimerError::NotCounting);
    }
    write(LVT_TIMER, PERIODIC | TIMER as u32);
    write(INITIAL_COUNT, counts_per_tick);
    Ok(Timer {
        mode,
        counts_per_tick,
    })
}

/// Turns interrupts on and checks ticks against the legacy timer.
pub fn self_test() -> Result<u64, TimerError> {
    // SAFETY: `init` succeeded, so every vector has a handler.
    unsafe { cpu::enable_interrupts() };
    let start = ticks();
    let mut elapsed = 0;
    while ticks() < start + 10 {
        if elapsed >= 2_000 {
            return Err(TimerError::NoInterrupts);
        }
        wait_10_ms()?;
        elapsed += 10;
    }
    // Generous, because an emulator can be paused by its host. This catches a
    // wrong divisor or an interrupt storm, not small errors.
    if (30..=1_000).contains(&elapsed) {
        Ok(ticks() - start)
    } else {
        Err(TimerError::WrongRate(elapsed))
    }
}
