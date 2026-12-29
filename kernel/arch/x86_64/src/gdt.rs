//! Segment descriptors and the task state segment.
//!
//! Long mode barely uses segmentation, but the TSS supplies known-good stacks
//! for faults that can happen when the current stack is unusable.

use core::arch::asm;
use core::cell::UnsafeCell;

pub const KERNEL_CODE: u16 = 0x08;
const KERNEL_DATA: u16 = 0x10;
/// The low two bits request privilege level 3.
pub const USER_DATA: u16 = 0x18 | 3;
pub const USER_CODE: u16 = 0x20 | 3;
const TSS: u16 = 0x28;

/// Interrupt stack table slots, as numbered in IDT entries.
pub const IST_DOUBLE_FAULT: u8 = 1;
pub const IST_NMI: u8 = 2;
pub const IST_MACHINE_CHECK: u8 = 3;

const FAULT_STACK_SIZE: usize = 16 * 1024;

#[repr(C, align(16))]
struct FaultStack(UnsafeCell<[u8; FAULT_STACK_SIZE]>);

// SAFETY: only the processor's exception entry uses this memory; Rust code
// takes its address and nothing else.
unsafe impl Sync for FaultStack {}

static FAULT_STACKS: [FaultStack; 3] =
    [const { FaultStack(UnsafeCell::new([0; FAULT_STACK_SIZE])) }; 3];

#[repr(C, packed(4))]
struct TaskState {
    reserved0: u32,
    privilege_stacks: [u64; 3],
    reserved1: u64,
    interrupt_stacks: [u64; 7],
    reserved2: u64,
    reserved3: u16,
    io_map_base: u16,
}

const _: () = assert!(size_of::<TaskState>() == 104);

struct Tables {
    tss: UnsafeCell<TaskState>,
    gdt: UnsafeCell<[u64; 7]>,
}

// SAFETY: written by `init` on the boot processor, then read only by hardware.
// `set_kernel_stack` changes one field with interrupts masked.
unsafe impl Sync for Tables {}

static TABLES: Tables = Tables {
    tss: UnsafeCell::new(TaskState {
        reserved0: 0,
        privilege_stacks: [0; 3],
        reserved1: 0,
        interrupt_stacks: [0; 7],
        reserved2: 0,
        reserved3: 0,
        io_map_base: size_of::<TaskState>() as u16,
    }),
    gdt: UnsafeCell::new([
        0,
        0x00AF_9A00_0000_FFFF, // ring 0 code, 64-bit
        0x00CF_9200_0000_FFFF, // ring 0 data
        0x00CF_F200_0000_FFFF, // ring 3 data
        0x00AF_FA00_0000_FFFF, // ring 3 code, 64-bit
        0,                     // TSS, low half
        0,                     // TSS, high half
    ]),
};

#[repr(C, packed)]
pub struct TablePointer {
    pub limit: u16,
    pub base: u64,
}

/// # Safety
/// Must be called exactly once, on the boot processor, before interrupts are
/// enabled.
pub unsafe fn init() {
    let tss = TABLES.tss.get();
    let gdt = TABLES.gdt.get();
    let address = tss as u64;
    let limit = size_of::<TaskState>() as u64 - 1;

    // SAFETY: the caller guarantees exclusive access. The descriptors refer to
    // statics, so they stay valid. The far return reloads CS with the 64-bit
    // code descriptor just installed.
    unsafe {
        let mut stacks = [0; 7];
        for (slot, stack) in stacks.iter_mut().zip(&FAULT_STACKS) {
            *slot = stack.0.get() as u64 + FAULT_STACK_SIZE as u64;
        }
        (*tss).interrupt_stacks = stacks;
        (*gdt)[5] = limit
            | (address & 0xFF_FFFF) << 16
            | 0x89 << 40 // present, available 64-bit TSS
            | (address >> 24 & 0xFF) << 56;
        (*gdt)[6] = address >> 32;

        let pointer = TablePointer {
            limit: size_of::<[u64; 7]>() as u16 - 1,
            base: gdt as u64,
        };
        asm!(
            "lgdt [{pointer}]",
            "push {code}",
            "lea {scratch}, [rip + 2f]",
            "push {scratch}",
            "retfq",
            "2:",
            "mov ds, {data:x}",
            "mov es, {data:x}",
            "mov ss, {data:x}",
            "xor {scratch:e}, {scratch:e}",
            "mov fs, {scratch:x}",
            "mov gs, {scratch:x}",
            "ltr {tss:x}",
            pointer = in(reg) &pointer,
            code = in(reg) KERNEL_CODE as u64,
            data = in(reg) KERNEL_DATA as u64,
            tss = in(reg) TSS as u64,
            scratch = out(reg) _,
        );
    }
}

/// Sets the stack that the processor switches to when it leaves user mode.
///
/// # Safety
/// `top` must be the top of the stack of the thread about to run. Interrupts
/// must be masked.
pub unsafe fn set_kernel_stack(top: u64) {
    // SAFETY: exclusive, because interrupts are masked and there is one
    // processor. The structure is packed, so the field may be misaligned.
    unsafe {
        (&raw mut (*TABLES.tss.get()).privilege_stacks)
            .cast::<u64>()
            .write_unaligned(top);
    }
}
