//! Virtio block device: the disk that virtual machines offer. Read-only.
//!
//! One request at a time, completed by an interrupt.

use crate::devices::PciDriver;
use crate::process::Endpoint;
use crate::sync::{InterruptLock, KernelLock};
use crate::virtio::{self, Device, Part, Queue, read, write};
use crate::{error, interrupts, paging, thread};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use ynot_abi::devices::{DiskRequest, MAX_SECTORS, SECTOR_SIZE};
use ynot_kernel_core::pci::Address;
use ynot_kernel_core::scheduler::ThreadId;

pub const DRIVER: PciDriver = PciDriver {
    kind: "disk",
    vendor: virtio::VENDOR,
    devices: &[0x1001, 0x1042],
    start,
    on_interrupt,
};

// Layout of the page that holds the request.
const DATA: u64 = 0x800;
const RESULT: u64 = 16;

const TIMEOUT: u64 = 5 * interrupts::TICKS_PER_SECOND as u64;

struct Disk {
    device: Device,
    queue: Queue,
    /// Physical address of a page that the device uses.
    request: u64,
    sectors: u64,
}

/// Holds the disk while no program is using it.
static DISK: KernelLock<Option<Disk>> = KernelLock::new(None);
static WAITER: InterruptLock<Option<ThreadId>> = InterruptLock::new(None);

fn start(address: Address, vector: u8) -> Result<String, &'static str> {
    let mut device = Device::prepare(address, 0, vector)?;
    let queue = device.add_queue(0, true)?;
    let request = virtio::shared_page()?;
    device.run();
    let half = |offset| device.config::<u32>(offset) as u64;
    let sectors = half(0) | half(4) << 32;
    *DISK.lock() = Some(Disk {
        device,
        queue,
        request,
        sectors,
    });
    Ok(format!("virtio, {} KiB, read-only", sectors / 2))
}

impl Disk {
    /// `Ok(None)` if the request was refused. After an error the device is
    /// stopped and must not be used again.
    fn read(&mut self, sector: u64, count: u8) -> Result<Option<Box<[u8]>>, &'static str> {
        assert!((1..=MAX_SECTORS).contains(&count));
        let end = sector.checked_add(count as u64);
        if end.is_none_or(|end| end > self.sectors) {
            return Ok(None);
        }
        let length = count as usize * SECTOR_SIZE;
        let request = paging::direct(self.request) as u64;
        write(request, 0u32); // a read
        write(request + 4, 0u32);
        write(request + 8, sector);
        write(request + RESULT, 0xFFu8);
        let part = |offset, length, device_writes| Part {
            physical: self.request + offset,
            length,
            device_writes,
        };
        let parts = [
            part(0, 16, false),
            part(DATA, length as u32, true),
            part(RESULT, 1, true),
        ];
        self.queue.offer(0, &parts);
        self.wait()?;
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
    fn wait(&mut self) -> Result<(), &'static str> {
        let deadline = interrupts::ticks() + TIMEOUT;
        while interrupts::ticks() < deadline {
            *WAITER.lock() = Some(thread::current());
            if self.queue.next_finished().is_some() {
                return Ok(());
            }
            thread::block_until(deadline);
        }
        self.device.stop();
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

fn on_interrupt() {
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
