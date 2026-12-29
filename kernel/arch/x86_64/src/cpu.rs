//! Processor identification, control registers and port I/O.

use core::arch::asm;
use core::fmt;

pub fn halt() -> ! {
    loop {
        // SAFETY: stops this processor with interrupts masked.
        unsafe { asm!("cli", "hlt", options(nomem, nostack)) }
    }
}

/// # Safety
/// The port write must not violate memory safety through a device side effect.
pub unsafe fn out8(port: u16, value: u8) {
    // SAFETY: guaranteed by the caller.
    unsafe {
        asm!("out dx, al", in("dx") port, in("al") value, options(nomem, nostack, preserves_flags))
    }
}

/// # Safety
/// As for [`out8`].
pub unsafe fn out32(port: u16, value: u32) {
    // SAFETY: guaranteed by the caller.
    unsafe {
        asm!("out dx, eax", in("dx") port, in("eax") value, options(nomem, nostack, preserves_flags))
    }
}

/// # Safety
/// As for [`out8`]; reads can have side effects too.
pub unsafe fn in8(port: u16) -> u8 {
    let value;
    // SAFETY: guaranteed by the caller.
    unsafe {
        asm!("in al, dx", in("dx") port, out("al") value, options(nomem, nostack, preserves_flags))
    }
    value
}

macro_rules! control_register {
    ($read:ident, $write:ident, $name:literal) => {
        #[allow(dead_code)]
        pub fn $read() -> u64 {
            let value;
            // SAFETY: reading a control register has no side effects.
            unsafe { asm!(concat!("mov {}, ", $name), out(reg) value, options(nomem, nostack, preserves_flags)) }
            value
        }

        /// # Safety
        /// The new value must keep all current mappings and assumptions valid.
        #[allow(dead_code)]
        pub unsafe fn $write(value: u64) {
            // SAFETY: guaranteed by the caller.
            unsafe { asm!(concat!("mov ", $name, ", {}"), in(reg) value, options(nostack, preserves_flags)) }
        }
    };
}

control_register!(read_cr0, write_cr0, "cr0");
control_register!(read_cr2, write_cr2, "cr2");
control_register!(read_cr3, write_cr3, "cr3");
control_register!(read_cr4, write_cr4, "cr4");

/// Discards the cached translation for one page.
pub fn flush_page(virt: u64) {
    // SAFETY: only affects the translation cache, never memory contents.
    unsafe { asm!("invlpg [{}]", in(reg) virt, options(nostack, preserves_flags)) }
}

pub fn read_msr(register: u32) -> u64 {
    let (low, high): (u32, u32);
    // SAFETY: callers name registers that exist on this processor; an unknown
    // one raises a reported fault rather than undefined behaviour.
    unsafe {
        asm!("rdmsr", in("ecx") register, out("eax") low, out("edx") high,
            options(nomem, nostack, preserves_flags));
    }
    (high as u64) << 32 | low as u64
}

/// # Safety
/// The write must not change how the processor accesses memory in a way that
/// breaks running code.
pub unsafe fn write_msr(register: u32, value: u64) {
    // SAFETY: guaranteed by the caller.
    unsafe {
        asm!("wrmsr", in("ecx") register, in("eax") value as u32, in("edx") (value >> 32) as u32,
            options(nostack, preserves_flags));
    }
}

pub fn disable_interrupts() {
    // SAFETY: masking interrupts cannot violate memory safety. Not `nomem`, so
    // that memory accesses are not moved out of the masked section.
    unsafe { asm!("cli", options(nostack)) }
}

pub fn interrupts_enabled() -> bool {
    let flags: u64;
    // SAFETY: copies the flags register through the stack.
    unsafe { asm!("pushfq", "pop {}", out(reg) flags, options(nomem, preserves_flags)) }
    flags & 1 << 9 != 0
}

/// # Safety
/// Exception and interrupt handling must be initialised.
pub unsafe fn enable_interrupts() {
    // SAFETY: guaranteed by the caller.
    unsafe { asm!("sti", options(nostack)) }
}

/// Sleeps until the next interrupt has been handled. Interrupts must be on.
pub fn wait_for_interrupt() {
    // SAFETY: only pauses this processor.
    unsafe { asm!("hlt", options(nostack, preserves_flags)) }
}

/// Returns EAX, EBX, ECX, EDX.
fn cpuid(leaf: u32) -> [u32; 4] {
    let (a, b, c, d);
    // SAFETY: CPUID has no side effects. LLVM reserves RBX, so it is swapped
    // back by hand.
    unsafe {
        asm!("mov {b:r}, rbx", "cpuid", "xchg {b:r}, rbx",
            b = out(reg) b, inout("eax") leaf => a, inout("ecx") 0 => c, out("edx") d,
            options(nomem, nostack, preserves_flags));
    }
    [a, b, c, d]
}

/// ASCII text assembled from CPUID registers.
struct Text<const N: usize>([u8; N]);

impl<const N: usize> Text<N> {
    fn new(words: impl Iterator<Item = u32>) -> Self {
        let mut bytes = [0; N];
        for (slot, byte) in bytes.iter_mut().zip(words.flat_map(u32::to_le_bytes)) {
            *slot = byte;
        }
        Self(bytes)
    }
}

impl<const N: usize> fmt::Display for Text<N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = self.0.split(|b| *b == 0).next().unwrap_or(&[]);
        f.write_str(core::str::from_utf8(text).unwrap_or("?").trim())
    }
}

pub struct Processor {
    vendor: Text<12>,
    brand: Text<48>,
    signature: u32,
    leaf7_ebx: u32,
    leaf7_ecx: u32,
    hypervisor: bool,
    pub has_apic: bool,
    pub has_x2apic: bool,
}

const SMEP: u32 = 1 << 7;
const SMAP: u32 = 1 << 20;
const UMIP: u32 = 1 << 2;

impl Processor {
    pub fn identify() -> Self {
        let [max_leaf, b, c, d] = cpuid(0);
        let [signature, _, features, features_edx] = cpuid(1);
        let leaf7 = if max_leaf >= 7 { cpuid(7) } else { [0; 4] };
        let has_brand = cpuid(0x8000_0000)[0] >= 0x8000_0004;
        let brand = (0x8000_0002..=0x8000_0004)
            .filter(|_| has_brand)
            .flat_map(cpuid);
        Self {
            vendor: Text::new([b, d, c].into_iter()),
            brand: Text::new(brand),
            signature,
            leaf7_ebx: leaf7[1],
            leaf7_ecx: leaf7[2],
            hypervisor: features & 1 << 31 != 0,
            has_apic: features_edx & 1 << 9 != 0,
            has_x2apic: features & 1 << 21 != 0,
        }
    }

    /// Turns on every supervisor protection this processor supports.
    pub fn enable_protections(&self) -> Protections {
        let protections = Protections {
            smep: self.leaf7_ebx & SMEP != 0,
            smap: self.leaf7_ebx & SMAP != 0,
            umip: self.leaf7_ecx & UMIP != 0,
        };
        let mut cr4 = read_cr4();
        for (enabled, bit) in [
            (protections.umip, 11),
            (protections.smep, 20),
            (protections.smap, 21),
        ] {
            if enabled {
                cr4 |= 1 << bit;
            }
        }
        // SAFETY: CR0.WP makes read-only mappings bind the kernel too. The CR4
        // bits were reported as supported and only restrict access to user
        // pages, of which there are none.
        unsafe {
            write_cr0(read_cr0() | 1 << 16);
            write_cr4(cr4);
        }
        protections
    }
}

impl fmt::Display for Processor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = self.signature;
        let base_family = s >> 8 & 0xF;
        let family = base_family
            + if base_family == 0xF {
                s >> 20 & 0xFF
            } else {
                0
            };
        let extended = matches!(base_family, 0x6 | 0xF);
        let model = (s >> 4 & 0xF) | if extended { s >> 12 & 0xF0 } else { 0 };
        write!(
            f,
            "{} \"{}\" family {family} model {model} stepping {}{}",
            self.vendor,
            self.brand,
            s & 0xF,
            if self.hypervisor {
                " (virtual machine)"
            } else {
                ""
            },
        )
    }
}

pub struct Protections {
    smep: bool,
    smap: bool,
    umip: bool,
}

impl fmt::Display for Protections {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = |on| if on { "on" } else { "unsupported" };
        write!(
            f,
            "write-protect on, smep {}, smap {}, umip {}",
            state(self.smep),
            state(self.smap),
            state(self.umip)
        )
    }
}
