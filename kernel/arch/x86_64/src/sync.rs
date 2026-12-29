//! Locks that are safe to use with preemption and interrupts.
//!
//! * [`KernelLock`] stops preemption while held. It is the normal choice.
//!   Interrupt handlers must not take one.
//! * [`InterruptLock`] also masks interrupts, so handlers may share the data.
//!   Hold it briefly.
//!
//! With one processor, neither kind is ever contended: nothing else can run
//! while one is held. Blocking while holding one is a bug, and panics.

use crate::{cpu, thread};
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use ynot_kernel_core::sync::{SpinGuard, SpinLock};

/// Nested [`KernelLock`]s held. Global, because a thread is never switched out
/// while it is not zero.
static HELD: AtomicU32 = AtomicU32::new(0);
/// A switch was due while preemption was off.
static SWITCH_PENDING: AtomicBool = AtomicBool::new(false);

pub fn preemption_allowed() -> bool {
    HELD.load(Ordering::Relaxed) == 0
}

pub fn request_switch() {
    SWITCH_PENDING.store(true, Ordering::Relaxed);
}

struct PreemptionOff;

impl PreemptionOff {
    fn new() -> Self {
        HELD.fetch_add(1, Ordering::Acquire);
        Self
    }
}

impl Drop for PreemptionOff {
    fn drop(&mut self) {
        let outermost = HELD.fetch_sub(1, Ordering::Release) == 1;
        // With interrupts masked this is a handler or an `InterruptLock`
        // section, where switching is not allowed. The next tick will do it.
        if outermost && cpu::interrupts_enabled() && SWITCH_PENDING.swap(false, Ordering::Relaxed) {
            thread::yield_now();
        }
    }
}

pub struct KernelLock<T>(SpinLock<T>);

/// Fields drop in order: the lock is released before preemption resumes.
pub struct KernelGuard<'a, T> {
    inner: SpinGuard<'a, T>,
    _preemption: PreemptionOff,
}

impl<T> KernelLock<T> {
    pub const fn new(value: T) -> Self {
        Self(SpinLock::new(value))
    }

    pub fn lock(&self) -> KernelGuard<'_, T> {
        let preemption = PreemptionOff::new();
        KernelGuard {
            inner: self.0.lock(),
            _preemption: preemption,
        }
    }

    /// For fault reporting, which may have interrupted the holder.
    pub fn try_lock(&self) -> Option<KernelGuard<'_, T>> {
        let preemption = PreemptionOff::new();
        Some(KernelGuard {
            inner: self.0.try_lock()?,
            _preemption: preemption,
        })
    }
}

impl<T> Deref for KernelGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner
    }
}

impl<T> DerefMut for KernelGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}

/// Masks interrupts until dropped, then restores the previous state.
pub struct InterruptsOff {
    were_enabled: bool,
}

impl InterruptsOff {
    pub fn new() -> Self {
        let were_enabled = cpu::interrupts_enabled();
        cpu::disable_interrupts();
        Self { were_enabled }
    }
}

impl Drop for InterruptsOff {
    fn drop(&mut self) {
        if self.were_enabled {
            // SAFETY: they were enabled before, so handlers are in place.
            unsafe { cpu::enable_interrupts() }
        }
    }
}

pub struct InterruptLock<T>(SpinLock<T>);

/// Fields drop in order: the lock is released before interrupts resume.
pub struct InterruptGuard<'a, T> {
    inner: SpinGuard<'a, T>,
    _interrupts: InterruptsOff,
}

impl<T> InterruptLock<T> {
    pub const fn new(value: T) -> Self {
        Self(SpinLock::new(value))
    }

    pub fn lock(&self) -> InterruptGuard<'_, T> {
        let interrupts = InterruptsOff::new();
        InterruptGuard {
            inner: self.0.lock(),
            _interrupts: interrupts,
        }
    }

    /// For fault reporting, which may have interrupted the holder.
    pub fn try_lock(&self) -> Option<InterruptGuard<'_, T>> {
        let interrupts = InterruptsOff::new();
        Some(InterruptGuard {
            inner: self.0.try_lock()?,
            _interrupts: interrupts,
        })
    }
}

impl<T> Deref for InterruptGuard<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner
    }
}

impl<T> DerefMut for InterruptGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.inner
    }
}
