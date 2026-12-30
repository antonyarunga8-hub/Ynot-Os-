//! Virtio network card. Moves Ethernet frames between the card and one program,
//! and never looks inside them.

use crate::devices::PciDriver;
use crate::process::Endpoint;
use crate::sync::{InterruptLock, KernelLock};
use crate::virtio::{self, Device, ENTRIES, Part, Queue};
use crate::{paging, thread};
use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use ynot_abi::Error;
use ynot_abi::devices::{MAX_FRAME, MIN_FRAME};
use ynot_kernel_core::pci::Address;
use ynot_kernel_core::scheduler::ThreadId;
use ynot_x86_paging::PAGE_SIZE;

pub const DRIVER: PciDriver = PciDriver {
    kind: "network",
    vendor: virtio::VENDOR,
    devices: &[0x1000, 0x1041],
    start,
    on_interrupt,
};

/// The card reports its address.
const FEATURE_ADDRESS: u32 = 1 << 5;
const RECEIVE: u16 = 0;
const TRANSMIT: u16 = 1;

/// Comes before every frame. All zero when sending, and ignored when receiving,
/// because no feature that uses it is on.
const HEADER: usize = 12;
/// Holds the header and any frame that Ethernet allows.
const BUFFER: u64 = 2048;
/// Ethernet's minimum, without its checksum. Shorter frames are padded.
const SHORTEST: usize = 60;
const _: () = assert!(HEADER + MAX_FRAME <= BUFFER as usize);

/// One buffer for each place in a queue.
struct Buffers(Vec<u64>);

impl Buffers {
    fn new() -> Result<Self, &'static str> {
        let count = ENTRIES as u64 * BUFFER / PAGE_SIZE;
        (0..count)
            .map(|_| virtio::shared_page())
            .collect::<Result<_, _>>()
            .map(Self)
    }

    fn physical(&self, place: u16) -> u64 {
        let offset = place as u64 * BUFFER;
        self.0[(offset / PAGE_SIZE) as usize] + offset % PAGE_SIZE
    }
}

pub struct Card {
    address: [u8; 6],
    receiving: Queue,
    received: Buffers,
    transmitting: Queue,
    transmitted: Buffers,
    /// Places in `transmitting` that the card is not using.
    free: Vec<u16>,
}

/// Holds the card while no program is using it.
static CARD: KernelLock<Option<Card>> = KernelLock::new(None);
static WAITER: InterruptLock<Option<ThreadId>> = InterruptLock::new(None);

fn start(address: Address, vector: u8) -> Result<String, &'static str> {
    let mut device = Device::prepare(address, FEATURE_ADDRESS, vector)?;
    let mut card = Card {
        address: core::array::from_fn(|index| device.config(index as u64)),
        receiving: device.add_queue(RECEIVE, true)?,
        received: Buffers::new()?,
        // Finished ones are noticed when the next frame is sent.
        transmitting: device.add_queue(TRANSMIT, false)?,
        transmitted: Buffers::new()?,
        free: (0..ENTRIES).collect(),
    };
    device.run();
    (0..ENTRIES).for_each(|place| card.offer(place));
    let [a, b, c, d, e, f] = card.address;
    *CARD.lock() = Some(card);
    Ok(format!(
        "virtio, address {a:02x}:{b:02x}:{c:02x}:{d:02x}:{e:02x}:{f:02x}"
    ))
}

impl Card {
    /// Lets the card fill a buffer.
    fn offer(&mut self, place: u16) {
        let part = Part {
            physical: self.received.physical(place),
            length: BUFFER as u32,
            device_writes: true,
        };
        self.receiving.offer(place, &[part]);
    }

    /// The next frame that is not too long for a message.
    fn receive(&mut self) -> Option<Box<[u8]>> {
        while let Some((place, written)) = self.receiving.next_finished() {
            let length = (written as usize).saturating_sub(HEADER);
            let frame = (MIN_FRAME..=MAX_FRAME).contains(&length).then(|| {
                let mut frame = alloc::vec![0; length].into_boxed_slice();
                let source = paging::direct(self.received.physical(place) + HEADER as u64);
                // SAFETY: the card has finished with this buffer, which holds
                // the header and the longest frame.
                unsafe { source.copy_to_nonoverlapping(frame.as_mut_ptr(), length) };
                frame
            });
            self.offer(place);
            if frame.is_some() {
                return frame;
            }
        }
        None
    }

    /// Sends a frame. Drops it if the card is too busy or it is not a frame, as
    /// networks may.
    fn transmit(&mut self, frame: &[u8]) {
        while let Some((place, _)) = self.transmitting.next_finished() {
            self.free.push(place);
        }
        if !(MIN_FRAME..=MAX_FRAME).contains(&frame.len()) {
            return;
        }
        let Some(place) = self.free.pop() else {
            return;
        };
        let physical = self.transmitted.physical(place);
        let target = paging::direct(physical);
        // SAFETY: the card is not using this buffer, which holds the header and
        // the longest frame.
        unsafe {
            target.write_bytes(0, HEADER + SHORTEST);
            target
                .add(HEADER)
                .copy_from_nonoverlapping(frame.as_ptr(), frame.len());
        }
        let part = Part {
            physical,
            length: (HEADER + frame.len().max(SHORTEST)) as u32,
            device_writes: false,
        };
        self.transmitting.offer(place, &[part]);
    }

    /// Moves frames both ways until the other end closes. Never waits for the
    /// program: frames that it does not take in time are dropped.
    fn exchange(&mut self, client: &Endpoint) {
        loop {
            // Before looking, so that nothing can arrive unnoticed.
            *WAITER.lock() = Some(thread::current());
            while let Some(frame) = self.receive() {
                if client.try_send(frame) == Err(Error::Closed) {
                    return;
                }
            }
            match client.try_receive(MAX_FRAME) {
                Ok(frame) => self.transmit(&frame),
                Err(Error::WouldWait) => thread::block(),
                Err(_) => return,
            }
        }
    }
}

fn on_interrupt() {
    let waiter = WAITER.lock().take();
    if let Some(waiter) = waiter {
        thread::wake(waiter);
    }
}

/// Sends the card's address, then exchanges frames until the other end closes.
/// Without a card, it closes the channel at once.
pub fn serve(client: Endpoint) {
    let Some(mut card) = CARD.lock().take() else {
        return;
    };
    // What arrived before anyone listened is out of date.
    while card.receive().is_some() {}
    if client.send(card.address.into()).is_ok() {
        card.exchange(&client);
    }
    *CARD.lock() = Some(card);
}
