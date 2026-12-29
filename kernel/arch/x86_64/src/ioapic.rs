//! Routes the interrupts of older devices, through the I/O APIC.

use crate::sync::KernelLock;
use crate::{interrupts, paging};
use alloc::vec::Vec;
use ynot_kernel_core::acpi::{InterruptModel, Override};
use ynot_x86_paging::PAGE_SIZE;

const SELECT: u64 = 0x00;
const WINDOW: u64 = 0x10;

const VERSION: u32 = 1;
/// Two registers for each input.
const REDIRECTION: u32 = 0x10;

const ACTIVE_LOW: u32 = 1 << 13;
const LEVEL_TRIGGERED: u32 = 1 << 15;
const MASKED: u32 = 1 << 16;

struct Controller {
    registers: u64,
    first_input: u32,
    inputs: u32,
}

impl Controller {
    fn read(&self, register: u32) -> u32 {
        // SAFETY: `init` mapped this page. The caller holds the lock, so the
        // two steps are not interleaved.
        unsafe {
            ((self.registers + SELECT) as *mut u32).write_volatile(register);
            ((self.registers + WINDOW) as *const u32).read_volatile()
        }
    }

    fn write(&self, register: u32, value: u32) {
        // SAFETY: as for `read`. Only interrupt routing is affected.
        unsafe {
            ((self.registers + SELECT) as *mut u32).write_volatile(register);
            ((self.registers + WINDOW) as *mut u32).write_volatile(value);
        }
    }
}

struct Routing {
    controllers: Vec<Controller>,
    overrides: Vec<Override>,
}

static ROUTING: KernelLock<Option<Routing>> = KernelLock::new(None);

/// Takes over every controller and masks all of their inputs.
///
/// # Safety
/// `model` must come from this machine's firmware. Must be called once.
pub unsafe fn init(model: InterruptModel) -> Result<(), &'static str> {
    let mut controllers = Vec::new();
    for found in &model.io_apics {
        let address = found.address as u64;
        if !address.is_multiple_of(PAGE_SIZE) {
            return Err("an I/O APIC is not page aligned");
        }
        // SAFETY: firmware says that this page holds the controller's
        // registers, and nothing else uses it.
        let registers = unsafe { paging::map_device(address) };
        let mut controller = Controller {
            registers: registers.map_err(|_| "an I/O APIC could not be mapped")?,
            first_input: found.first_input,
            inputs: 0,
        };
        controller.inputs = (controller.read(VERSION) >> 16 & 0xFF) + 1;
        for input in 0..controller.inputs {
            controller.write(REDIRECTION + 2 * input, MASKED);
        }
        controllers.push(controller);
    }
    *ROUTING.lock() = Some(Routing {
        controllers,
        overrides: model.overrides,
    });
    Ok(())
}

/// Delivers a legacy interrupt line to this processor as `vector`.
pub fn route(line: u8, vector: u8) -> Result<(), &'static str> {
    let guard = ROUTING.lock();
    let routing = guard.as_ref().ok_or("there is no I/O APIC")?;
    let changed = routing.overrides.iter().find(|o| o.line == line);
    let input = changed.map_or(line as u32, |o| o.input);
    let mut entry = vector as u32;
    if changed.is_some_and(|o| o.active_low) {
        entry |= ACTIVE_LOW;
    }
    if changed.is_some_and(|o| o.level_triggered) {
        entry |= LEVEL_TRIGGERED;
    }
    let (controller, input) = routing
        .controllers
        .iter()
        .find_map(|c| {
            let input = input.checked_sub(c.first_input)?;
            (input < c.inputs).then_some((c, input))
        })
        .ok_or("no I/O APIC has that input")?;
    // The half that unmasks the input goes last.
    let register = REDIRECTION + 2 * input;
    controller.write(register + 1, (interrupts::apic_id() as u32) << 24);
    controller.write(register, entry);
    Ok(())
}
