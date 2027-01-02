//! Tries to break out of its process, in the way named by the first message.
//! Only in the test image.
#![no_std]
#![no_main]

use core::arch::asm;
use core::hint::black_box;
use core::ptr::{addr_of, addr_of_mut};
use ynot_programs::churn;
use ynot_user::abi::memory::{MAX_MEMORY, region_address};
use ynot_user::abi::{Error, MAX_LOG, MAX_MESSAGE, NO_HANDLE, STACK_TOP, call};
use ynot_user::memory::{SharedMemory, open};
use ynot_user::{
    Handle, channel, close, log, poll, raw_call, receive, receive_handle, send, stop, wait,
};

ynot_user::program!(main);

const KERNEL_IMAGE: u64 = 0xFFFF_FFFF_8000_0000;
const DIRECT_MAP: u64 = 0xFFFF_8000_0000_0000;

/// Every process has this at the same address.
static mut PRIVATE: [u8; 3 * 4096] = [0; 3 * 4096];

fn main(channel: Option<Handle>) -> u32 {
    let mut buffer = [0; 32];
    let Some(channel) = channel else {
        return 90;
    };
    // The right to a window stays open, if there is one. While it is, the display
    // service cannot end.
    let Ok((message, _)) = receive_handle(channel, &mut buffer) else {
        return 91;
    };
    let (seed, name) = message.split_first().unwrap_or((&0, &[]));
    attack(channel, *seed, core::str::from_utf8(name).unwrap_or(""))
}

#[inline(never)]
#[allow(unconditional_recursion)]
fn overflow_stack(depth: u64) -> u64 {
    let frame = black_box([depth; 64]);
    overflow_stack(depth + 1) + frame[0]
}

fn read(address: u64) {
    // SAFETY: none, on purpose; the processor must refuse.
    unsafe { asm!("mov {0}, [{0}]", inout(reg) address => _) }
}

fn write(address: u64) {
    // SAFETY: none, on purpose; the processor must refuse.
    unsafe { asm!("mov byte ptr [{}], 1", in(reg) address) }
}

fn execute(address: u64) {
    // SAFETY: none, on purpose; the processor must refuse.
    unsafe { asm!("call {}", in(reg) address, clobber_abi("C")) }
}

/// Returns only if the attack was not stopped, or does not need stopping.
fn attack(channel: Handle, seed: u8, name: &str) -> u32 {
    // SAFETY: none. Each instruction must be stopped by the processor.
    unsafe {
        match name {
            "read-null" => read(0),
            "read-kernel" => read(KERNEL_IMAGE),
            "read-direct-map" => read(DIRECT_MAP + 0x10_0000),
            "write-kernel" => write(KERNEL_IMAGE),
            "execute-kernel" => execute(KERNEL_IMAGE),
            "write-code" => write(main as *const () as u64),
            "write-constant" => write(name_of_constant()),
            "execute-stack" => execute([0xC3u8; 16].as_ptr() as u64),
            "execute-data" => execute(addr_of!(PRIVATE) as u64),
            "above-stack" => read(STACK_TOP),
            "stack-overflow" => drop(black_box(overflow_stack(0))),
            "divide" => asm!("xor edx, edx", "xor ecx, ecx", "div ecx",
                out("eax") _, out("ecx") _, out("edx") _),
            "invalid-opcode" => asm!("ud2"),
            "halt" => asm!("hlt"),
            "mask-interrupts" => asm!("cli"),
            "port-io" => asm!("out 0xf4, al", in("al") 0u8),
            "read-cr3" => asm!("mov {}, cr3", out(reg) _),
            "write-msr" => asm!("wrmsr", in("ecx") 0x1Bu32, in("eax") 0, in("edx") 0),
            "load-tables" => asm!("lidt [{}]", in(reg) &[0u64; 2]),
            "fake-timer" => asm!("int 0x30"),
            "breakpoint" => asm!("int3"),
            // Set the trap flag, so that a debug exception follows.
            "single-step" => asm!("pushfq", "or qword ptr [rsp], 0x100", "popfq", "nop"),
            "vector-registers" => asm!("xorps xmm0, xmm0", out("xmm0") _),
            "x87" => asm!("fld1", out("st(0)") _),
            // Never stops, so everything else must run in spite of it. Also what
            // it does if the first message is empty: in place of the desktop, or
            // started with `draw`.
            "spin" | "" => loop {
                asm!("pause");
            },
            // For being stopped in every state that a program can be in.
            "call-forever" => loop {
                let _ = close(Handle(999));
            },
            "send-forever" => while send(channel, b"more").is_ok() {},
            // Tries to clear the screen and to erase what others wrote.
            "draw" => {
                let _ = send(channel, b"\x0C\x08\x08drawn\x1B[2J");
                return 0;
            }
            "poll-forever" => drop(poll(&[channel])),
            "wait-forever" => return with_process(channel, |p| wait(p).map(drop)),
            "stop-self" => return with_process(channel, stop),
            "system-calls" => return bad_system_calls(channel),
            "alignment-flag" => return alignment_flag(),
            "wild-stack" => return wild_stack(),
            "handles" => return exhaust_handles(),
            "registers" => return churn(seed as u64),
            "memory" => return private_memory(channel, seed),
            "forge-log" => {
                let _ = log("line\n[info ] boot: forged \x1b[2J");
                return 0;
            }
            "share" => return share(channel),
            "write-shared" => write(shared(channel).address()),
            "execute-shared" => execute(shared(channel).address()),
            "past-shared" => {
                let memory = shared(channel);
                read(memory.address() + 4 * memory.len() as u64);
            }
            "after-unmap" => {
                let memory = shared(channel);
                let address = memory.address();
                // Works, and puts it in the processor's translation cache.
                read(address);
                drop(memory);
                read(address);
            }
            "unmapped-shared" => {
                let _ = receive_handle(channel, &mut [0; 8]);
                read(region_address(0));
            }
            "hold-shared" => {
                let memory = shared(channel);
                let _ = send(channel, b"ready");
                loop {
                    memory.set(1, memory.get(1).wrapping_add(1));
                }
            }
            _ => return 92,
        }
    }
    93
}

/// Maps the memory that arrives in a message.
fn shared(channel: Handle) -> SharedMemory {
    let given = receive_handle(channel, &mut [0; 8]).map(|(_, given)| given);
    let memory = given.ok().flatten().and_then(|handle| open(handle).ok());
    memory.expect("shared memory")
}

/// Keeps the rules: changes the last word, then sees a change in the middle.
fn share(channel: Handle) -> u32 {
    let memory = shared(channel);
    let last = memory.len() - 1;
    if memory.get(0) != 0x1234 {
        return 1;
    }
    memory.set(last, memory.get(0) + 1);
    let _ = send(channel, b"ready");
    let _ = receive(channel, &mut [0; 8]);
    if memory.get(last / 2) == 0x4321 && memory.get(0) == 0x1234 {
        0
    } else {
        2
    }
}

/// Uses a process handle that arrives in a message. Says so if it gets past it.
fn with_process(channel: Handle, action: fn(Handle) -> Result<(), Error>) -> u32 {
    let Ok((_, Some(process))) = receive_handle(channel, &mut [0; 8]) else {
        return 94;
    };
    let _ = action(process);
    let _ = send(channel, b"still here");
    95
}

/// The address of something in read-only data.
fn name_of_constant() -> u64 {
    static CONSTANT: [u64; 2] = [1, 2];
    black_box(&CONSTANT).as_ptr() as u64
}

/// With AC set, SMAP does not protect the kernel. The kernel must clear it, and
/// panics if it did not.
fn alignment_flag() -> u32 {
    // SAFETY: changes only this program's flags, and restores them. The call
    // number is unknown, so the kernel touches no memory.
    let status = unsafe {
        let status: u64;
        asm!("pushfq", "or qword ptr [rsp], 0x40000", "popfq", "int 0x80",
            "pushfq", "and qword ptr [rsp], ~0x40000", "popfq",
            inout("rax") 1000u64 => status, out("rdx") _);
        status
    };
    if status == Error::UnknownCall as u64 {
        0
    } else {
        1
    }
}

/// The kernel must not use the program's stack pointer for anything.
fn wild_stack() -> u32 {
    // SAFETY: the stack pointer is restored before the stack is used again.
    let status = unsafe {
        let status: u64;
        asm!("mov r12, rsp", "mov rsp, {wild}", "int 0x80", "mov rsp, r12",
            wild = in(reg) 0x8000_0000_0000_0000u64,
            inout("rax") 1000u64 => status, out("rdx") _, out("r12") _);
        status
    };
    if status == Error::UnknownCall as u64 {
        0
    } else {
        1
    }
}

/// Fills some memory, lets another process do the same, then checks it.
fn private_memory(channel: Handle, seed: u8) -> u32 {
    // SAFETY: this program has one thread, and this is the only reference.
    let memory = unsafe { &mut *addr_of_mut!(PRIVATE) };
    if memory.iter().any(|b| *b != 0) {
        return 1;
    }
    memory.fill(seed);
    let ready = send(channel, b"ready");
    let go = receive(channel, &mut [0; 8]).map(drop);
    if ready.is_err() || go.is_err() {
        return 2;
    }
    if black_box(memory).iter().all(|b| *b == seed) {
        0
    } else {
        3
    }
}

fn exhaust_handles() -> u32 {
    let mut count = 0;
    loop {
        match channel() {
            Ok(_) => count += 2,
            Err(Error::LimitReached) if count > 0 => return 0,
            Err(_) => return 1,
        }
        if count > 100_000 {
            return 2;
        }
    }
}

/// Passes bad arguments of every kind. Each must fail with the right error, and
/// must not disturb the kernel. Returns the number of the first that did not.
fn bad_system_calls(channel: Handle) -> u32 {
    let own = channel.0 as u64;
    let mut buffer = [0u8; 16];
    let good = buffer.as_mut_ptr() as u64;
    let code = main as *const () as u64;
    let (closed, open) = match ynot_user::channel() {
        Ok((a, b)) if close(a).is_ok() => (a.0 as u64, b.0 as u64),
        _ => return 200,
    };
    let none = NO_HANDLE as u64;
    let cases = [
        // The first number after the last call.
        (call::UNMAP + 1, [0; 4], Error::UnknownCall),
        (1000, [0; 4], Error::UnknownCall),
        (u64::MAX, [u64::MAX; 4], Error::UnknownCall),
        // Reading memory that is not the program's.
        (call::LOG, [KERNEL_IMAGE, 16, 0, 0], Error::BadAddress),
        (call::LOG, [DIRECT_MAP, 16, 0, 0], Error::BadAddress),
        (call::LOG, [0, 16, 0, 0], Error::BadAddress),
        (call::LOG, [u64::MAX - 7, 16, 0, 0], Error::BadAddress),
        (call::LOG, [1 << 47, 1, 0, 0], Error::BadAddress),
        (call::LOG, [(1 << 47) - 1, 1, 0, 0], Error::BadAddress),
        (call::LOG, [1 << 63, 16, 0, 0], Error::BadAddress),
        // Starts in the stack and runs past its end.
        (call::LOG, [STACK_TOP - 8, 16, 0, 0], Error::BadAddress),
        (call::LOG, [good, MAX_LOG as u64 + 1, 0, 0], Error::TooLong),
        (call::LOG, [good, u64::MAX, 0, 0], Error::TooLong),
        (call::SEND, [own, KERNEL_IMAGE, 16, 0], Error::BadAddress),
        (
            call::SEND,
            [own, good, MAX_MESSAGE as u64 + 1, 0],
            Error::TooLong,
        ),
        // Having the kernel write where the program may not.
        (call::RECEIVE, [own, KERNEL_IMAGE, 16, 0], Error::BadAddress),
        (call::RECEIVE, [own, DIRECT_MAP, 16, 0], Error::BadAddress),
        (call::RECEIVE, [own, code, 16, 0], Error::BadAddress),
        (call::RECEIVE, [own, good, u64::MAX, 0], Error::TooLong),
        // Handles it does not have, or of the wrong kind.
        (call::SEND, [closed, good, 1, none], Error::BadHandle),
        (call::SEND, [none, good, 1, none], Error::BadHandle),
        (call::SEND, [1 << 32 | own, good, 1, none], Error::BadHandle),
        (call::RECEIVE, [77, good, 16, 0], Error::BadHandle),
        (call::CLOSE, [closed, 0, 0, 0], Error::BadHandle),
        (call::CLOSE, [none, 0, 0, 0], Error::BadHandle),
        (call::WAIT, [own, 0, 0, 0], Error::BadHandle),
        (call::STOP, [own, 0, 0, 0], Error::BadHandle),
        (call::STOP, [none, 0, 0, 0], Error::BadHandle),
        // Starting a program without the right to.
        (call::START, [own, good, 0, none], Error::BadHandle),
        (call::START, [0, good, 4, none], Error::BadHandle),
        (call::LOAD, [own, good, none, 0], Error::BadHandle),
        (call::LOAD, [none, good, none, 0], Error::BadHandle),
        (call::SEND, [open, good, 1, none], Error::Closed),
        (call::RECEIVE, [open, good, 16, 0], Error::Closed),
        // Giving away what it does not have, or an end through itself.
        (call::SEND, [own, good, 1, 77], Error::BadHandle),
        (call::SEND, [own, good, 1, 1 << 32], Error::BadHandle),
        (call::SEND, [own, good, 1, own], Error::BadHandle),
        (
            call::TRY_SEND,
            [own, DIRECT_MAP, 1, none],
            Error::BadAddress,
        ),
        // Shared memory that is too large, or is something else.
        (
            call::MEMORY,
            [MAX_MEMORY as u64 + 1, 0, 0, 0],
            Error::TooLong,
        ),
        (call::MEMORY, [u64::MAX, 0, 0, 0], Error::TooLong),
        (call::VIEW, [own, 0, 0, 0], Error::BadHandle),
        (call::VIEW, [none, 0, 0, 0], Error::BadHandle),
        (call::MAP, [own, 0, 0, 0], Error::BadHandle),
        (call::MAP, [closed, 0, 0, 0], Error::BadHandle),
        (call::UNMAP, [region_address(0), 0, 0, 0], Error::BadAddress),
        (call::UNMAP, [code & !0xFFF, 0, 0, 0], Error::BadAddress),
        (call::UNMAP, [KERNEL_IMAGE, 0, 0, 0], Error::BadAddress),
        // Waiting for a list that is not the program's memory, or too long.
        (call::POLL, [KERNEL_IMAGE, 4, 0, 0], Error::BadAddress),
        (call::POLL, [good, 65, 0, 0], Error::TooLong),
        (call::POLL, [good, 1 << 62, 0, 0], Error::TooLong),
    ];
    for (index, (number, arguments, expected)) in cases.into_iter().enumerate() {
        // SAFETY: `buffer` is the only valid memory among the arguments.
        let (status, _) = unsafe { raw_call(number, arguments) };
        if status != expected as u64 {
            return index as u32 + 1;
        }
    }
    0
}
