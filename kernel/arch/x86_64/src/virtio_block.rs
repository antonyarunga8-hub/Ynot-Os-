//! Virtio block device: the disk that virtual machines offer. Read-only.
//!
//! One request at a time, completed by an interrupt. The device can write to
//! any memory, so it is trusted like the rest of the hardware.

use crate::devices::{Ports, write_config};
use crate::process::Endpoint;
use crate::sync::{InterruptLock, KernelLock};
use crate::{error, interrupts, memory, paging, thread};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::sync::atomic::{Ordering, fence};
use ynot_abi::devices::{DiskRequest, MAX_SECTORS, SECTOR_SIZE};
use ynot_kernel_core::pci::{Address, ConfigSpace, Function, bar, capabilities};
use ynot_kernel_core::scheduler::ThreadId;
use ynot_x86_paging::PAGE_SIZE;

const VENDOR: u16 = 0x1AF4;
const DEVICES: [u16; 2] = [0x1001, 0x1042];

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

// Layout of the page that holds the queue.
const AVAILABLE: u64 = 0x400;
const USED: u64 = 0x800;
const ENTRIES: u16 = 4;
// Layout of the page that holds the request.
const DATA: u64 = 0x800;
const RESULT: u64 = 16;

const NEXT: u16 = 1;
const DEVICE_WRITES: u16 = 2;

const TIMEOUT: u64 = 5 * interrupts::TICKS_PER_SECOND as u64;

pub struct Disk {
    common: u64,
    notify: u64,
    /// Physical addresses of two pages that the device uses.
    queue: u64,
    request: u64,
    sectors: u64,
    /// Requests made so far, modulo 2^16 as the device counts them.
    made: u16,
}

/// Holds the disk while no program is using it.
static DISK: KernelLock<Option<Disk>> = KernelLock::new(None);
static WAITER: InterruptLock<Option<ThreadId>> = InterruptLock::new(None);

fn read<T: Copy>(address: u64) -> T {
    // SAFETY: private to this file, which passes only device registers that it
    // mapped, or its own pages in the direct map, with suitable alignment.
    unsafe { (address as *const T).read_volatile() }
}

fn write<T: Copy>(address: u64, value: T) {
    // SAFETY: as for `read`.
    unsafe { (address as *mut T).write_volatile(value) }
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

/// Finds the first supported disk and starts it. `Ok(None)` if there is none.
pub fn init(functions: &[Function]) -> Result<Option<u64>, &'static str> {
    let supported = |f: &&Function| f.vendor == VENDOR && DEVICES.contains(&f.device);
    let Some(function) = functions.iter().find(supported) else {
        return Ok(None);
    };
    let disk = Disk::start(function.address)?;
    let sectors = disk.sectors;
    *DISK.lock() = Some(disk);
    Ok(Some(sectors))
}

impl Disk {
    fn start(address: Address) -> Result<Self, &'static str> {
        let mut registers = Registers::default();
        let (mut common, mut notify, mut device, mut msix) = (None, None, None, None);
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
                    4 => device = device.or(Some(location)),
                    _ => {}
                }
            }
        }
        let missing = "it does not support virtio 1.0";
        let common = registers.map(common.ok_or(missing)?)?;
        let device = registers.map(device.ok_or(missing)?)?;
        let (notify, multiplier) = notify.ok_or(missing)?;
        let (msix, table) = msix.ok_or("it does not support MSI-X")?;

        // Memory access and bus mastering on, legacy interrupt line off.
        let command = Ports.read(address, 4) & 0xFFFF;
        write_config(address, 4, command | 1 << 1 | 1 << 2 | 1 << 10);

        write(common + STATUS, 0u8);
        let deadline = interrupts::ticks() + TIMEOUT;
        while read::<u8>(common + STATUS) != 0 {
            if interrupts::ticks() > deadline {
                return Err("it did not reset");
            }
            thread::sleep(1);
        }
        write(common + STATUS, ACKNOWLEDGE);
        write(common + STATUS, ACKNOWLEDGE | DRIVER);

        // Accept nothing except version 1, which is required.
        write(common + DEVICE_FEATURE_SELECT, 1u32);
        if read::<u32>(common + DEVICE_FEATURE) & VERSION_1 == 0 {
            return Err(missing);
        }
        write(common + DRIVER_FEATURE_SELECT, 0u32);
        write(common + DRIVER_FEATURE, 0u32);
        write(common + DRIVER_FEATURE_SELECT, 1u32);
        write(common + DRIVER_FEATURE, VERSION_1);
        write(common + STATUS, ACKNOWLEDGE | DRIVER | FEATURES_OK);
        if read::<u8>(common + STATUS) & FEATURES_OK == 0 {
            return Err("it refused the features");
        }

        // One vector, for completed requests.
        let entry = registers.map(table)?;
        write(entry, interrupts::message_address());
        write(entry + 4, 0u32);
        write(entry + 8, interrupts::DISK as u32);
        write(entry + 12, 0u32);
        let control = Ports.read(address, msix);
        write_config(address, msix, control & !(1 << 30) | 1 << 31);
        write(common + CONFIG_VECTOR, NO_VECTOR);

        write(common + QUEUE_SELECT, 0u16);
        if read::<u16>(common + QUEUE_SIZE) < ENTRIES {
            return Err("its queue is too small");
        }
        write(common + QUEUE_SIZE, ENTRIES);
        write(common + QUEUE_VECTOR, 0u16);
        if read::<u16>(common + QUEUE_VECTOR) != 0 {
            return Err("it has no interrupt to spare");
        }
        let page = || {
            let frame = memory::allocate_frame().ok_or("out of memory")?.address();
            // SAFETY: the frame is ours, and the direct map covers it.
            unsafe { paging::direct(frame).write_bytes(0, PAGE_SIZE as usize) };
            Ok::<_, &'static str>(frame)
        };
        // These stay with the device for good.
        let (queue, request) = (page()?, page()?);
        for (register, value) in [
            (QUEUE_DESCRIPTORS, queue),
            (QUEUE_AVAILABLE, queue + AVAILABLE),
            (QUEUE_USED, queue + USED),
        ] {
            // The specification allows these to be written in two halves only.
            write(common + register, value as u32);
            write(common + register + 4, (value >> 32) as u32);
        }
        let offset = read::<u16>(common + QUEUE_NOTIFY_OFFSET) as u64 * multiplier as u64;
        let notify = registers.map(notify + offset)?;
        write(common + QUEUE_ENABLE, 1u16);
        write(
            common + STATUS,
            ACKNOWLEDGE | DRIVER | FEATURES_OK | DRIVER_OK,
        );
        let half = |offset| read::<u32>(device + offset) as u64;
        Ok(Self {
            common,
            notify,
            queue,
            request,
            sectors: half(0) | half(4) << 32,
            made: 0,
        })
    }

    /// `Ok(None)` if the request was refused. After an error the device is
    /// stopped and must not be used again.
    fn read(&mut self, sector: u64, count: u8) -> Result<Option<Box<[u8]>>, &'static str> {
        assert!((1..=MAX_SECTORS).contains(&count));
        let end = sector.checked_add(count as u64);
        if end.is_none_or(|end| end > self.sectors) {
            return Ok(None);
        }
        let length = count as usize * SECTOR_SIZE;
        let memory = |physical: u64| paging::direct(physical) as u64;
        let request = memory(self.request);
        write(request, 0u32); // a read
        write(request + 4, 0u32);
        write(request + 8, sector);
        write(request + RESULT, 0xFFu8);
        // The request, then room for the data, then room for the result.
        let parts = [
            (self.request, 16, NEXT),
            (self.request + DATA, length as u32, NEXT | DEVICE_WRITES),
            (self.request + RESULT, 1, DEVICE_WRITES),
        ];
        for (index, (address, length, flags)) in parts.into_iter().enumerate() {
            let descriptor = memory(self.queue) + index as u64 * 16;
            write(descriptor, address);
            write(descriptor + 8, length);
            write(descriptor + 12, flags);
            write(descriptor + 14, index as u16 + 1);
        }
        let available = memory(self.queue + AVAILABLE);
        write(available + 4 + (self.made % ENTRIES) as u64 * 2, 0u16);
        // The device must see all of that before the new count.
        fence(Ordering::SeqCst);
        self.made = self.made.wrapping_add(1);
        write(available + 2, self.made);
        fence(Ordering::SeqCst);
        write(self.notify, 0u16);

        self.wait()?;
        fence(Ordering::SeqCst);
        if read::<u8>(request + RESULT) != 0 {
            return Ok(None);
        }
        let mut data = alloc::vec![0; length].into_boxed_slice();
        let source = paging::direct(self.request + DATA);
        // SAFETY: the device has finished, the page is ours, and the longest
        // read fits in what follows `DATA`.
        unsafe { source.copy_to_nonoverlapping(data.as_mut_ptr(), length) };
        Ok(Some(data))
    }

    /// Waits for the device's interrupt. One that never comes is an error, even
    /// if the data has arrived.
    fn wait(&self) -> Result<(), &'static str> {
        let used = paging::direct(self.queue + USED) as u64 + 2;
        let deadline = interrupts::ticks() + TIMEOUT;
        while interrupts::ticks() < deadline {
            *WAITER.lock() = Some(thread::current());
            if read::<u16>(used) == self.made {
                return Ok(());
            }
            thread::block_until(deadline);
        }
        // Stops it from writing to memory later.
        write(self.common + STATUS, 0u8);
        Err("it did not finish a request")
    }

    fn answer(&mut self, message: &[u8]) -> Result<Box<[u8]>, &'static str> {
        Ok(match DiskRequest::decode(message) {
            Some(DiskRequest::Capacity) => self.sectors.to_le_bytes().into(),
            Some(DiskRequest::Read { sector, count }) => {
                self.read(sector, count)?.unwrap_or_default()
            }
            None => Box::default(),
        })
    }
}

/// Called by the interrupt handler.
pub fn on_interrupt() {
    let waiter = WAITER.lock().take();
    if let Some(waiter) = waiter {
        thread::wake(waiter);
    }
}

/// Answers requests until the other end closes. Without a disk, it closes the
/// channel at once.
pub fn serve(client: Endpoint) {
    let Some(mut disk) = DISK.lock().take() else {
        return;
    };
    while let Ok(message) = client.receive(ynot_abi::MAX_MESSAGE) {
        match disk.answer(&message) {
            Ok(answer) => {
                if client.send(answer).is_err() {
                    break;
                }
            }
            Err(problem) => {
                error!("disk", "stopped: {problem}");
                return;
            }
        }
    }
    *DISK.lock() = Some(disk);
}
