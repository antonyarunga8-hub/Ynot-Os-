//! Exception and interrupt entry, and exception decoding and reporting.

use crate::gdt::{self, TablePointer};
use crate::syscall::{self, Outcome};
use crate::{cpu, error, info, interrupts, log, qemu, thread};
use core::arch::{asm, global_asm};
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicU64, Ordering};
use ynot_abi::ExitStatus;

const VECTORS: usize = 256;
const FIRST_INTERRUPT: u64 = 32;
const BREAKPOINT: u64 = 3;
const PAGE_FAULT: u64 = 14;
const SYSTEM_CALL: u64 = ynot_abi::VECTOR as u64;

/// Register state at the point of the exception. The layout matches the push
/// order in the assembly below.
#[repr(C)]
pub struct TrapFrame {
    r15: u64,
    r14: u64,
    r13: u64,
    r12: u64,
    r11: u64,
    r10: u64,
    r9: u64,
    r8: u64,
    rbp: u64,
    rdi: u64,
    rsi: u64,
    rdx: u64,
    rcx: u64,
    rbx: u64,
    rax: u64,
    vector: u64,
    error_code: u64,
    rip: u64,
    cs: u64,
    rflags: u64,
    rsp: u64,
    ss: u64,
}

// One stub per vector. Vectors without a hardware error code push a zero, so
// every frame has the same shape. The processor aligns RSP to 16 bytes before
// pushing; 22 quadwords later it is aligned again, as the ABI needs at a call.
global_asm!(
    r#"
.macro exception_stub vector, has_code
exception_\vector:
    .if \has_code == 0
    push 0
    .endif
    push \vector
    jmp exception_common
.endm

.section .text
.altmacro
.macro exception_stub_for vector
    .if (\vector == 8) || ((\vector >= 10) && (\vector <= 14)) || (\vector == 17) || (\vector == 21) || (\vector == 29) || (\vector == 30)
    exception_stub \vector, 1
    .else
    exception_stub \vector, 0
    .endif
.endm
.set i, 0
.rept 256
    exception_stub_for %i
    .set i, i + 1
.endr

exception_common:
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    cld
    // A program controls its flags. Clear AC, which would suspend SMAP. The
    // CLAC instruction does not exist on every processor.
    pushfq
    and qword ptr [rsp], ~{flag_ac}
    popfq
    mov rdi, rsp
    call {dispatch}
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    add rsp, 16
    iretq

.section .rodata
.balign 8
exception_stubs:
.macro exception_stub_address vector
    .quad exception_\vector
.endm
.set i, 0
.rept 256
    exception_stub_address %i
    .set i, i + 1
.endr
.noaltmacro
.section .text
"#,
    dispatch = sym dispatch,
    flag_ac = const cpu::FLAG_AC,
);

unsafe extern "C" {
    #[link_name = "exception_stubs"]
    static STUBS: [u64; VECTORS];
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Gate {
    offset_low: u16,
    selector: u16,
    ist: u8,
    attributes: u8,
    offset_middle: u16,
    offset_high: u32,
    reserved: u32,
}

impl Gate {
    const EMPTY: Self = Self {
        offset_low: 0,
        selector: 0,
        ist: 0,
        attributes: 0,
        offset_middle: 0,
        offset_high: 0,
        reserved: 0,
    };

    /// `from_user` lets programs raise the vector with an `int` instruction.
    fn interrupt(handler: u64, ist: u8, from_user: bool) -> Self {
        Self {
            offset_low: handler as u16,
            selector: gdt::KERNEL_CODE,
            ist,
            // Present interrupt gate, for ring 3 or ring 0.
            attributes: if from_user { 0xEE } else { 0x8E },
            offset_middle: (handler >> 16) as u16,
            offset_high: (handler >> 32) as u32,
            reserved: 0,
        }
    }
}

struct Idt(UnsafeCell<[Gate; VECTORS]>);

// SAFETY: written once by `init`, then read only by hardware.
unsafe impl Sync for Idt {}

static IDT: Idt = Idt(UnsafeCell::new([Gate::EMPTY; VECTORS]));

/// # Safety
/// Must be called exactly once, after [`gdt::init`].
pub unsafe fn init() {
    let idt = IDT.0.get();
    // SAFETY: the caller guarantees exclusive access; every handler address
    // refers to a stub above, and the table is a static.
    unsafe {
        for (vector, (gate, stub)) in (*idt).iter_mut().zip(&STUBS).enumerate() {
            let ist = match vector {
                2 => gdt::IST_NMI,
                8 => gdt::IST_DOUBLE_FAULT,
                18 => gdt::IST_MACHINE_CHECK,
                _ => 0,
            };
            *gate = Gate::interrupt(*stub, ist, vector as u64 == SYSTEM_CALL);
        }
        let pointer = TablePointer {
            limit: size_of::<[Gate; VECTORS]>() as u16 - 1,
            base: idt as u64,
        };
        asm!("lidt [{}]", in(reg) &pointer, options(readonly, nostack, preserves_flags));
    }
}

static BREAKPOINTS: AtomicU64 = AtomicU64::new(0);

/// Takes a breakpoint exception and confirms that execution resumed with
/// register state intact.
pub fn self_test() -> bool {
    let before = BREAKPOINTS.load(Ordering::Relaxed);
    let pattern = 0x5AFE_C0DE_1234_5678u64;
    let mut value = pattern;
    // SAFETY: the handler for vector 3 returns to the next instruction.
    unsafe { asm!("int3", inout("r12") value) };
    value = core::hint::black_box(value);
    value == pattern && BREAKPOINTS.load(Ordering::Relaxed) == before + 1
}

fn name(vector: u64) -> &'static str {
    match vector {
        0 => "divide error",
        1 => "debug",
        2 => "non-maskable interrupt",
        3 => "breakpoint",
        4 => "overflow",
        5 => "bound range exceeded",
        6 => "invalid opcode",
        7 => "device not available",
        8 => "double fault",
        10 => "invalid TSS",
        11 => "segment not present",
        12 => "stack-segment fault",
        13 => "general protection fault",
        14 => "page fault",
        16 => "x87 floating-point error",
        17 => "alignment check",
        18 => "machine check",
        19 => "SIMD floating-point error",
        20 => "virtualization exception",
        21 => "control protection exception",
        29 => "VMM communication exception",
        30 => "security exception",
        32.. => "unexpected interrupt",
        _ => "reserved vector",
    }
}

/// Double faults, non-maskable interrupts and machine checks are not caused by
/// what a program does, and run on their own stacks. They are always fatal.
fn is_program_fault(vector: u64) -> bool {
    vector < FIRST_INTERRUPT && !matches!(vector, 2 | 8 | 18)
}

extern "C" fn dispatch(frame: &mut TrapFrame) {
    let from_user = frame.cs & 3 == 3;
    if from_user && (frame.vector == SYSTEM_CALL || is_program_fault(frame.vector)) {
        // Read first: another thread may fault once interrupts are on.
        let cr2 = cpu::read_cr2();
        // SAFETY: this is the thread's own stack, and it holds no locks.
        unsafe { cpu::enable_interrupts() };
        if serve_program(frame, cr2) {
            thread::exit();
        }
        return;
    }
    if frame.vector == BREAKPOINT {
        BREAKPOINTS.fetch_add(1, Ordering::Relaxed);
        info!("cpu", "breakpoint at {:#x}, resuming", frame.rip);
        return;
    }
    if frame.vector >= FIRST_INTERRUPT && interrupts::handle(frame.vector) {
        if from_user {
            // The only chance to end a program that never calls the kernel.
            thread::exit_if_stopped();
        }
        return;
    }
    report(frame);
    qemu::exit_if_requested(qemu::Outcome::Failure);
    cpu::halt()
}

/// Handles a system call or stops a program that faulted. Returns whether the
/// thread must exit. It exits in the caller, once everything here is dropped.
fn serve_program(frame: &mut TrapFrame, cr2: u64) -> bool {
    let process = thread::current_process().expect("user mode without a process");
    let status = if frame.vector == SYSTEM_CALL {
        let arguments = [frame.rdi, frame.rsi, frame.rdx, frame.r10];
        match syscall::handle_call(&process, frame.rax, arguments) {
            Outcome::Return(status, value) => {
                (frame.rax, frame.rdx) = (status, value);
                if !process.is_stopping() {
                    return false;
                }
                ExitStatus::Stopped
            }
            Outcome::Exit(status) => status,
        }
    } else {
        error!(
            "process",
            "'{}' caused exception {} ({}) at {:#x}",
            process.name,
            frame.vector,
            name(frame.vector),
            frame.rip
        );
        if frame.vector == PAGE_FAULT {
            report_page_fault(frame.error_code, cr2);
        }
        ExitStatus::Faulted(frame.vector as u8)
    };
    process.finish(status);
    true
}

fn report_page_fault(error_code: u64, address: u64) {
    let access = if error_code & 16 != 0 {
        "instruction fetch"
    } else if error_code & 2 != 0 {
        "write"
    } else {
        "read"
    };
    let cause = if error_code & 1 != 0 {
        "protection violation"
    } else {
        "page not mapped"
    };
    error!("cpu", "{access} at {address:#x}: {cause}");
}

fn report(f: &TrapFrame) {
    // Read first: a second fault while printing would overwrite it.
    let cr2 = cpu::read_cr2();
    log::reclaim_screen();
    error!(
        "cpu",
        "FATAL EXCEPTION {} ({}) error code {:#x}",
        f.vector,
        name(f.vector),
        f.error_code
    );
    if let Some(name) = thread::current_name() {
        error!("cpu", "in thread '{name}'");
    }
    if f.vector == PAGE_FAULT {
        report_page_fault(f.error_code, cr2);
    }
    error!(
        "cpu",
        "rip {:016x} cs  {:04x} rflags {:08x}", f.rip, f.cs, f.rflags
    );
    error!(
        "cpu",
        "rsp {:016x} ss  {:04x} cr3 {:016x}",
        f.rsp,
        f.ss,
        cpu::read_cr3()
    );
    error!(
        "cpu",
        "rax {:016x} rbx {:016x} rcx {:016x}", f.rax, f.rbx, f.rcx
    );
    error!(
        "cpu",
        "rdx {:016x} rsi {:016x} rdi {:016x}", f.rdx, f.rsi, f.rdi
    );
    error!(
        "cpu",
        "rbp {:016x} r8  {:016x} r9  {:016x}", f.rbp, f.r8, f.r9
    );
    error!(
        "cpu",
        "r10 {:016x} r11 {:016x} r12 {:016x}", f.r10, f.r11, f.r12
    );
    error!(
        "cpu",
        "r13 {:016x} r14 {:016x} r15 {:016x}", f.r13, f.r14, f.r15
    );
    error!("cpu", "system halted");
}
