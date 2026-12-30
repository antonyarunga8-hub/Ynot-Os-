//! What all virtio devices have in common: finding their registers, agreeing on
//! features, interrupts and queues. Virtio is how virtual machines offer
//! devices.
//!
//! A device can write to any memory, so it is trusted like other hardware.

use crate::devices::{Ports, write_config};
use crate::{interrupts, memory, paging, thread};
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};
use ynot_kernel_core::pci::{Address, ConfigSpace, bar, capabilities};
use ynot_x86_paging::PAGE_SIZE;

pub const VENDOR: u16 = 0x1AF4;

const CAPABILITY_MSIX: u8 = 0x11;
const CAPABILITY_VENDOR: u8 = 0x09;

// Offsets in the common configuration.
const DEVICE_FEATURE_SELECT: u64 = 0;
const DEVICE_FEATURE: u64 = 4;
const DRIVER_FEATURE_SELECT: u64 = 8;
const DRIVER_FEATURE: u64 = 12;
const CONFIG_VECTOR: u64 = 16;
const STATUS: u64 = 20;
const QUEUE_SELECT: u64 = 22;
const QUEUE_SIZE: u64 = 24;
const QUEUE_VECTOR: u64 = 26;
const QUEUE_ENABLE: u64 = 28;
const QUEUE_NOTIFY_OFFSET: u64 = 30;
const QUEUE_DESCRIPTORS: u64 = 32;
const QUEUE_AVAILABLE: u64 = 40;
const QUEUE_USED: u64 = 48;

const ACKNOWLEDGE: u8 = 1;
const DRIVER: u8 = 2;
const DRIVER_OK: u8 = 4;
const FEATURES_OK: u8 = 8;

/// In the second word of features: the device follows version 1 or later.
const VERSION_1: u32 = 1;
const NO_VECTOR: u16 = 0xFFFF;

// Layout of the page that holds a queue.
const AVAILABLE: u64 = 0x400;
const USED: u64 = 0x800;
pub const ENTRIES: u16 = 16;

const NEXT: u16 = 1;
const DEVICE_WRITES: u16 = 2;

const RESET_TICKS: u64 = 5 * interrupts::TICKS_PER_SECOND as u64;
const TOO_OLD: &str = "it does not support virtio 1.0";

pub fn read<T: Copy>(address: u64) -> T {
    // SAFETY: private to the virtio drivers, which pass only device registers
    // that are mapped, or their own pages in the direct map, suitably aligned.
    unsafe { (address as *const T).read_volatile() }
}

pub fn write<T: Copy>(address: u64, value: T) {
    // SAFETY: as for `read`.
    unsafe { (address as *mut T).write_volatile(value) }
}

/// A zeroed page for talking to a device, by its physical address. It stays
/// with the device for good.
pub fn shared_page() -> Result<u64, &'static str> {
    let frame = memory::allocate_frame().ok_or("out of memory")?.address();
    // SAFETY: the frame is ours, and the direct map covers it.
    unsafe { paging::direct(frame).write_bytes(0, PAGE_SIZE as usize) };
    Ok(frame)
}

/// Maps device registers. Several structures can share a page, but a page may
/// be mapped only once.
#[derive(Default)]
struct Registers(Vec<(u64, u64)>);

impl Registers {
    fn map(&mut self, physical: u64) -> Result<u64, &'static str> {
        let (page, offset) = (physical / PAGE_SIZE * PAGE_SIZE, physical % PAGE_SIZE);
        if let Some((_, mapped)) = self.0.iter().find(|(p, _)| *p == page) {
            return Ok(mapped + offset);
        }
        // SAFETY: the page belongs to this device, by its configuration space.
        let mapped =
            unsafe { paging::map_device(page) }.map_err(|_| "its registers could not be mapped")?;
        self.0.push((page, mapped));
        Ok(mapped + offset)
    }
}

pub struct Device {
    common: u64,
    /// What is specific to this kind of device.
    specific: u64,
    /// Physical, because each queue can use another page.
    notify: u64,
    multiplier: u32,
    registers: Registers,
}

impl Device {
    /// Resets the device and agrees on `features`, all of which are required,
    /// from the first word. Its interrupts will use `vector`.
    pub fn prepare(address: Address, features: u32, vector: u8) -> Result<Self, &'static str> {
        let mut registers = Registers::default();
        let (mut common, mut notify, mut specific, mut msix) = (None, None, None, None);
        for (id, offset) in capabilities(&Ports, address) {
            // Capabilities can sit near the end of the space.
            let word = |index: u8| match offset.checked_add(index * 4) {
                Some(at) => Ports.read(address, at),
                None => 0,
            };
            if id == CAPABILITY_MSIX {
                let table = word(1);
                let base = bar(&Ports, address, table as u8 & 7).ok_or("it has no MSI-X table")?;
                msix = Some((offset, base + (table & !7) as u64));
            } else if id == CAPABILITY_VENDOR {
                let kind = (word(0) >> 24) as u8;
                let Some(base) = bar(&Ports, address, word(1) as u8) else {
                    continue;
                };
                let location = base + word(2) as u64;
                match kind {
                    1 => common = common.or(Some(location)),
                    2 => notify = notify.or(Some((location, word(4)))),
                    4 => specific = specific.or(Some(location)),
                    _ => {}
                }
            }
        }
        let common = registers.map(common.ok_or(TOO_OLD)?)?;
        let specific = registers.map(specific.ok_or(TOO_OLD)?)?;
        let (notify, multiplier) = notify.ok_or(TOO_OLD)?;
        let (msix, table) = msix.ok_or("it does not support MSI-X")?;

        // Memory access and bus mastering on, legacy interrupt line off.
        let command = Ports.read(address, 4) & 0xFFFF;
        write_config(address, 4, command | 1 << 1 | 1 << 2 | 1 << 10);

        write(common + STATUS, 0u8);
        let deadline = interrupts::ticks() + RESET_TICKS;
        while read::<u8>(common + STATUS) != 0 {
            if interrupts::ticks() > deadline {
                return Err("it did not reset");
            }
            thread::sleep(1);
        }
        write(common + STATUS, ACKNOWLEDGE);
        write(common + STATUS, ACKNOWLEDGE | DRIVER);

        for (word, wanted) in [(0u32, features), (1, VERSION_1)] {
            write(common + DEVICE_FEATURE_SELECT, word);
            if read::<u32>(common + DEVICE_FEATURE) & wanted != wanted {
                return Err(if word == 1 {
                    TOO_OLD
                } else {
                    "it lacks a feature"
                });
            }
            write(common + DRIVER_FEATURE_SELECT, word);
            write(common + DRIVER_FEATURE, wanted);
        }
        write(common + STATUS, ACKNOWLEDGE | DRIVER | FEATURES_OK);
        if read::<u8>(common + STATUS) & FEATURES_OK == 0 {
            return Err("it refused the features");
        }

        // One vector, for every queue that has interrupts.
        let entry = registers.map(table)?;
        write(entry, interrupts::message_address());
        write(entry + 4, 0u32);
        write(entry + 8, vector as u32);
        write(entry + 12, 0u32);
        let control = Ports.read(address, msix);
        write_config(address, msix, control & !(1 << 30) | 1 << 31);
        write(common + CONFIG_VECTOR, NO_VECTOR);
        Ok(Self {
            common,
            specific,
            notify,
            multiplier,
            registers,
        })
    }

    /// Reads from the configuration of this kind of device.
    pub fn config<T: Copy>(&self, offset: u64) -> T {
        read(self.specific + offset)
    }

    pub fn add_queue(&mut self, index: u16, interrupts: bool) -> Result<Queue, &'static str> {
        let common = self.common;
        write(common + QUEUE_SELECT, index);
        if read::<u16>(common + QUEUE_SIZE) < ENTRIES {
            return Err("its queue is too small");
        }
        write(common + QUEUE_SIZE, ENTRIES);
        let vector = if interrupts { 0 } else { NO_VECTOR };
        write(common + QUEUE_VECTOR, vector);
        if read::<u16>(common + QUEUE_VECTOR) != vector {
            return Err("it has no interrupt to spare");
        }
        let page = shared_page()?;
        for (register, value) in [
            (QUEUE_DESCRIPTORS, page),
            (QUEUE_AVAILABLE, page + AVAILABLE),
            (QUEUE_USED, page + USED),
        ] {
            // The specification allows these to be written in two halves only.
            write(common + register, value as u32);
            write(common + register + 4, (value >> 32) as u32);
        }
        let offset = read::<u16>(common + QUEUE_NOTIFY_OFFSET) as u64 * self.multiplier as u64;
        let notify = self.registers.map(self.notify + offset)?;
        write(common + QUEUE_ENABLE, 1u16);
        Ok(Queue {
            index,
            page: paging::direct(page) as u64,
            notify,
            offered: 0,
            finished: 0,
        })
    }

    /// Lets the device start, once its queues exist.
    pub fn run(&self) {
        let status = ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK;
        write(self.common + STATUS, status);
    }

    /// Stops the device for good, so that it cannot write to memory later.
    pub fn stop(&self) {
        write(self.common + STATUS, 0u8);
    }
}

/// One piece of memory in a request.
pub struct Part {
    pub physical: u64,
    pub length: u32,
    pub device_writes: bool,
}

/// Requests to a device. Each starts at one of [`ENTRIES`] places and takes as
/// many as it has parts. The driver decides which are free.
pub struct Queue {
    index: u16,
    /// Mapped address of the page with its three tables.
    page: u64,
    notify: u64,
    /// Both count modulo 2^16, as the device does.
    offered: u16,
    finished: u16,
}

impl Queue {
    /// Hands a request to the device, using the places from `first` on.
    pub fn offer(&mut self, first: u16, parts: &[Part]) {
        assert!(!parts.is_empty() && first as usize + parts.len() <= ENTRIES as usize);
        for (place, part) in (first..).zip(parts) {
            let is_last = place as usize + 1 == first as usize + parts.len();
            let next = if is_last { 0 } else { NEXT };
            let writes = if part.device_writes { DEVICE_WRITES } else { 0 };
            let descriptor = self.page + place as u64 * 16;
            write(descriptor, part.physical);
            write(descriptor + 8, part.length);
            write(descriptor + 12, next | writes);
            write(descriptor + 14, if is_last { 0 } else { place + 1 });
        }
        let available = self.page + AVAILABLE;
        write(available + 4 + (self.offered % ENTRIES) as u64 * 2, first);
        // The device must see all of that before the new count.
        fence(Ordering::SeqCst);
        self.offered = self.offered.wrapping_add(1);
        write(available + 2, self.offered);
        fence(Ordering::SeqCst);
        write(self.notify, self.index);
    }

    /// The first place of the next request that the device has finished, and how
    /// much it wrote.
    pub fn next_finished(&mut self) -> Option<(u16, u32)> {
        let used = self.page + USED;
        if read::<u16>(used + 2) == self.finished {
            return None;
        }
        // Everything the device wrote before its count must be visible.
        fence(Ordering::SeqCst);
        let element = used + 4 + (self.finished % ENTRIES) as u64 * 8;
        self.finished = self.finished.wrapping_add(1);
        let first = read::<u32>(element) % ENTRIES as u32;
        Some((first as u16, read(element + 4)))
    }
}
