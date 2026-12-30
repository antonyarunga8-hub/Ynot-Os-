//! Deliberate faults, used by the boot test suite to prove that protections and
//! diagnostics really work. Compiled only with the `fault-injection` feature.

use crate::sync::KernelLock;
use crate::{cpu, error, heap, interrupts, memory, paging, process, thread, thread_tests};
use alloc::alloc::{alloc, dealloc};
use alloc::boxed::Box;
use alloc::vec::Vec;
use core::alloc::Layout;
use core::arch::asm;
use core::hint::black_box;
use ynot_abi::ExitStatus;
use ynot_boot_protocol::BootInfo;
use ynot_kernel_core::frames::{FRAME_SIZE, Frame};
use ynot_x86_paging::Access;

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
            "execute-heap" => {
                let code = black_box(Box::new([0xC3u8; 16]));
                asm!("call {}", in(reg) code.as_ptr(), clobber_abi("C"));
            }
            "write-kernel-alias" => {
                let alias = (info.direct_map_base + info.kernel_phys_base) as *mut u8;
                alias.write_volatile(0);
            }
            // Both use the page first, so a missing flush would go unnoticed
            // by the processor and the access would succeed.
            "write-after-protect" => {
                let page = scratch_page();
                page.write_volatile(1);
                paging::protect(page as u64, Access::READ_ONLY).expect("protect");
                page.write_volatile(2);
            }
            "read-after-unmap" => {
                let page = scratch_page();
                page.write_volatile(1);
                paging::unmap(page as u64).expect("unmap");
                page.read_volatile();
            }
            "heap-double-free" => {
                let layout = Layout::new::<[u8; 64]>();
                let block = black_box(alloc(layout));
                dealloc(block, layout);
                dealloc(black_box(block), layout);
            }
            "heap-corruption" => {
                let layout = Layout::new::<[u8; 64]>();
                let block = black_box(alloc(layout));
                dealloc(block, layout);
                black_box(block).write_volatile(0xFF);
                black_box(alloc(layout));
            }
            "thread-stack-overflow" => run_in_thread(|| {
                black_box(overflow_stack(0));
            }),
            "thread-panic" => run_in_thread(|| panic!("requested by the command line")),
            "block-with-lock" => {
                let lock = KernelLock::new(());
                let _held = lock.lock();
                thread::sleep(1);
            }
            "unexpected-interrupt" => asm!("int 0x80"),
            _ => error!("fault", "unknown fault '{name}'"),
        }
    }
    error!("fault", "NOT STOPPED: '{name}' returned");
}

fn run_in_thread(work: impl FnOnce() + Send + 'static) {
    thread::spawn("victim", work).expect("spawn").join();
}

/// A freshly mapped writable page.
fn scratch_page() -> *mut u8 {
    let frame = memory::allocate_frame().expect("a free frame");
    // SAFETY: the frame is ours, and nothing else uses the scratch address.
    unsafe { paging::map(paging::SCRATCH, frame.address(), Access::READ_WRITE) }.expect("map");
    paging::SCRATCH as *mut u8
}

/// Runs the first program again and again, and checks that no memory is lost.
pub fn repeat_init() -> Result<usize, &'static str> {
    const RUNS: usize = 20;
    let run = || match process::run_init() {
        Ok(ExitStatus::Exited(0)) => thread_tests::settle(),
        _ => Err("a run failed"),
    };
    // The first run may grow the heap and the page tables for stacks.
    run()?;
    let before = memory::stats();
    for _ in 0..RUNS {
        run()?;
    }
    heap::verify().map_err(|_| "the heap was damaged")?;
    if memory::stats() == before {
        Ok(RUNS)
    } else {
        Err("memory leaked")
    }
}

/// Takes and overwrites every free frame, checks that the kernel still works,
/// then returns them. Fails, probably with a crash, if the allocator owns
/// memory that something is still using.
pub fn exhaust_memory(info: &BootInfo) -> Result<usize, &'static str> {
    let words = (FRAME_SIZE / 8) as usize;
    let at = |address: u64| (info.direct_map_base + address) as *mut u64;
    thread_tests::settle()?;
    let before = memory::stats();

    // The first word of each frame links to the frame taken before it.
    let (mut last, mut count) = (0, 0);
    while let Some(frame) = memory::allocate_frame() {
        let base = at(frame.address());
        for i in 1..words {
            // SAFETY: the frame is ours and the direct map covers it.
            unsafe { base.add(i).write_volatile(frame.address() ^ i as u64) };
        }
        // SAFETY: as above.
        unsafe { base.write_volatile(last) };
        last = frame.address();
        count += 1;
    }
    if count != before.free {
        return Err("the free count was wrong");
    }

    let deadline = interrupts::ticks() + 5;
    while interrupts::ticks() < deadline {
        cpu::wait_for_interrupt();
    }
    if Vec::<u8>::new().try_reserve_exact(8 << 20).is_ok() {
        return Err("the heap grew without memory");
    }
    heap::verify().map_err(|_| "the heap was damaged")?;

    while last != 0 {
        let base = at(last);
        // SAFETY: still ours.
        let intact = (1..words).all(|i| unsafe { base.add(i).read_volatile() } == last ^ i as u64);
        if !intact {
            return Err("a frame was changed by something else");
        }
        let frame = Frame::from_address(last).ok_or("a link was damaged")?;
        // SAFETY: as above.
        last = unsafe { base.read_volatile() };
        memory::free_frame(frame).map_err(|_| "free was rejected")?;
    }
    if memory::stats() != before {
        return Err("frames leaked");
    }
    paging::self_test(info)?;
    heap::self_test()?;
    Ok(count)
}
