//! Deliberate faults, used by the boot test suite to prove that protections and
//! diagnostics really work. Compiled only with the `fault-injection` feature.

use crate::error;
use core::arch::asm;
use core::hint::black_box;
use ynot_boot_protocol::BootInfo;

static READ_ONLY: u64 = 1;

#[inline(never)]
#[allow(unconditional_recursion)]
fn overflow_stack(depth: u64) -> u64 {
    let frame = black_box([depth; 64]);
    overflow_stack(depth + 1) + frame[0]
}

/// Triggers the fault called `name`; returns only if it did not happen.
pub fn inject(name: &str, info: &BootInfo) {
    // SAFETY: none. Each arm is an intentional violation that must be stopped
    // by the processor; `error!` below reports the ones that are not.
    unsafe {
        match name {
            "panic" => panic!("requested by the command line"),
            "divide" => asm!("xor edx, edx", "xor ecx, ecx", "div ecx",
                out("eax") _, out("ecx") _, out("edx") _),
            "invalid-opcode" => asm!("ud2"),
            "null-read" => {
                asm!("mov {0}, [{0}]", inout(reg) 0u64 => _);
            }
            "identity-read" => {
                asm!("mov {0}, [{0}]", inout(reg) info.kernel_phys_base => _);
            }
            "write-rodata" => {
                asm!("mov qword ptr [{}], 2", in(reg) &raw const READ_ONLY);
            }
            "write-text" => {
                asm!("mov byte ptr [{}], 0xCC", in(reg) inject as *const () as u64);
            }
            // 0xC3 is `ret`, so without no-execute this would simply return.
            "execute-stack" => {
                let code = black_box([0xC3u8; 16]);
                asm!("call {}", in(reg) code.as_ptr(), clobber_abi("C"));
            }
            "execute-direct-map" => {
                let page = (info.direct_map_base + info.regions_phys) as *mut u8;
                page.write_volatile(0xC3);
                asm!("call {}", in(reg) page, clobber_abi("C"));
            }
            "stack-overflow" => {
                black_box(overflow_stack(0));
            }
            _ => error!("fault", "unknown fault '{name}'"),
        }
    }
    error!("fault", "NOT STOPPED: '{name}' returned");
}
