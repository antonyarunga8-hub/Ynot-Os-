//! Scheduling policy: which thread runs next.
//!
//! Round robin on one processor. This decides; the architecture code switches.
//!
//! Only [`Scheduler::add`] and [`Scheduler::remove`] touch the heap. Everything
//! a timer interrupt needs works in memory that was reserved earlier.

use alloc::collections::{BTreeMap, VecDeque};

/// Never reused, so a stale identifier cannot name a newer thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ThreadId(u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    /// In the ready queue exactly once.
    Ready,
    Running,
    Blocked,
    Sleeping {
        until: u64,
    },
    Exited,
}

#[derive(Debug)]
struct Entry {
    state: State,
    /// Set by a wake that found the thread awake. The next block consumes it
    /// and returns at once, so a wake just before a block is never lost.
    wake_pending: bool,
}

#[derive(Debug)]
pub struct Scheduler {
    threads: BTreeMap<ThreadId, Entry>,
    ready: VecDeque<ThreadId>,
    current: ThreadId,
    /// Runs only when nothing else can. Never in the ready queue.
    idle: ThreadId,
    next_id: u64,
}

impl Scheduler {
    /// Starts with the running thread, which gets the first identifier, and an
    /// idle thread, which gets the second.
    pub fn new() -> Self {
        let (current, idle) = (ThreadId(0), ThreadId(1));
        let entry = |state| Entry {
            state,
            wake_pending: false,
        };
        let mut this = Self {
            threads: BTreeMap::from([
                (current, entry(State::Running)),
                (idle, entry(State::Ready)),
            ]),
            ready: VecDeque::new(),
            current,
            idle,
            next_id: 2,
        };
        this.reserve();
        this
    }

    /// Every thread can be in the queue at most once.
    fn reserve(&mut self) {
        let missing = self.threads.len() - self.ready.len();
        self.ready.reserve(missing);
    }

    pub fn current(&self) -> ThreadId {
        self.current
    }

    pub fn idle(&self) -> ThreadId {
        self.idle
    }

    pub fn len(&self) -> usize {
        self.threads.len()
    }

    pub fn is_empty(&self) -> bool {
        false // the idle thread always exists
    }

    /// Adds a thread that is ready to run.
    pub fn add(&mut self) -> ThreadId {
        let id = ThreadId(self.next_id);
        self.next_id += 1;
        self.threads.insert(
            id,
            Entry {
                state: State::Ready,
                wake_pending: false,
            },
        );
        self.reserve();
        self.ready.push_back(id);
        id
    }

    /// Forgets an exited thread. Returns `false` for any other.
    pub fn remove(&mut self, id: ThreadId) -> bool {
        let exited = self
            .threads
            .get(&id)
            .is_some_and(|t| t.state == State::Exited);
        if exited && id != self.current {
            self.threads.remove(&id);
            return true;
        }
        false
    }

    /// Chooses the next thread and marks it running. The previous one goes to
    /// the back of the queue if it can still run.
    pub fn switch(&mut self) -> ThreadId {
        let previous = self.current;
        if let Some(entry) = self.threads.get_mut(&previous)
            && entry.state == State::Running
        {
            entry.state = State::Ready;
            if previous != self.idle {
                self.ready.push_back(previous);
            }
        }
        self.current = self.ready.pop_front().unwrap_or(self.idle);
        self.set_state(self.current, State::Running);
        self.current
    }

    /// Blocks the running thread until it is woken. Returns `false` if a wake
    /// was already pending, in which case it keeps running.
    pub fn block_current(&mut self) -> bool {
        self.pause_current(State::Blocked)
    }

    /// As [`Self::block_current`], but also wakes when the clock reaches `until`.
    pub fn sleep_current(&mut self, until: u64) -> bool {
        self.pause_current(State::Sleeping { until })
    }

    fn pause_current(&mut self, state: State) -> bool {
        assert!(self.current != self.idle, "the idle thread cannot block");
        let Some(entry) = self.threads.get_mut(&self.current) else {
            return false;
        };
        if core::mem::take(&mut entry.wake_pending) {
            return false;
        }
        entry.state = state;
        true
    }

    /// Marks the running thread as finished. It is never chosen again.
    pub fn exit_current(&mut self) {
        assert!(self.current != self.idle, "the idle thread cannot exit");
        self.set_state(self.current, State::Exited);
    }

    /// Makes a blocked or sleeping thread ready. Returns `false` if there is no
    /// such thread.
    pub fn wake(&mut self, id: ThreadId) -> bool {
        let Some(entry) = self.threads.get_mut(&id) else {
            return false;
        };
        match entry.state {
            State::Blocked | State::Sleeping { .. } => {
                entry.state = State::Ready;
                self.ready.push_back(id);
            }
            State::Ready | State::Running => entry.wake_pending = true,
            State::Exited => return false,
        }
        true
    }

    /// Wakes every sleeper whose time has come.
    pub fn advance_clock(&mut self, now: u64) {
        for (id, entry) in &mut self.threads {
            if matches!(entry.state, State::Sleeping { until } if until <= now) {
                entry.state = State::Ready;
                self.ready.push_back(*id);
            }
        }
    }

    fn set_state(&mut self, id: ThreadId, state: State) {
        if let Some(entry) = self.threads.get_mut(&id) {
            entry.state = state;
        }
    }
}

impl Default for Scheduler {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: ThreadId = ThreadId(0);
    const IDLE: ThreadId = ThreadId(1);

    fn check(s: &Scheduler) {
        let mut running = 0;
        for (id, entry) in &s.threads {
            let queued = s.ready.iter().filter(|q| *q == id).count();
            let expected = (entry.state == State::Ready && *id != s.idle) as usize;
            assert_eq!(queued, expected, "{id:?} {entry:?}");
            running += (entry.state == State::Running) as usize;
        }
        assert!(s.ready.iter().all(|id| s.threads.contains_key(id)));
        assert!(running <= 1);
    }

    #[test]
    fn ready_threads_take_turns() {
        let mut s = Scheduler::new();
        let (a, b) = (s.add(), s.add());
        let order: Vec<_> = (0..6).map(|_| s.switch()).collect();
        assert_eq!(order, [a, b, MAIN, a, b, MAIN]);
    }

    #[test]
    fn idle_runs_only_when_nothing_else_can() {
        let mut s = Scheduler::new();
        assert_eq!(s.switch(), MAIN);
        assert!(s.block_current());
        assert_eq!(s.switch(), IDLE);
        assert_eq!(s.switch(), IDLE);
        assert!(s.wake(MAIN));
        assert_eq!(s.switch(), MAIN);
        assert_eq!(s.switch(), MAIN);
    }

    #[test]
    fn a_wake_before_a_block_is_not_lost() {
        let mut s = Scheduler::new();
        assert!(s.wake(MAIN));
        assert!(!s.block_current());
        // Consumed: the second block really blocks.
        assert!(s.block_current());
        assert_eq!(s.switch(), IDLE);
    }

    #[test]
    fn sleepers_wake_on_time_or_early() {
        let mut s = Scheduler::new();
        assert!(s.sleep_current(10));
        assert_eq!(s.switch(), IDLE);
        s.advance_clock(9);
        assert_eq!(s.switch(), IDLE);
        s.advance_clock(10);
        assert_eq!(s.switch(), MAIN);
        assert!(s.sleep_current(100));
        s.switch();
        assert!(s.wake(MAIN));
        assert_eq!(s.switch(), MAIN);
    }

    #[test]
    fn exited_threads_never_run_and_can_be_removed_once() {
        let mut s = Scheduler::new();
        let a = s.add();
        assert!(!s.remove(a));
        s.switch();
        s.exit_current();
        assert!(!s.remove(a), "still the current thread");
        assert_eq!(s.switch(), MAIN);
        assert!(!s.wake(a));
        assert!(s.remove(a));
        assert!(!s.remove(a));
        assert_ne!(s.add(), a);
    }

    #[test]
    fn random_use_keeps_the_queue_consistent_without_allocating() {
        let mut s = Scheduler::new();
        let mut state = 0x853C_49E6_748F_EA9Bu64;
        let mut exited = Vec::new();
        let mut now = 0;
        for _ in 0..100_000 {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            let pick = (state >> 32) as usize;
            let can_pause = s.current != IDLE;
            match state % 8 {
                0 if s.len() < 40 => {
                    s.add();
                }
                1 if can_pause && s.current != MAIN => {
                    exited.push(s.current);
                    s.exit_current();
                    s.switch();
                }
                2 => {
                    if let Some(id) = exited.pop() {
                        assert!(s.remove(id));
                    }
                }
                other => {
                    let capacity = s.ready.capacity();
                    match other {
                        3 if can_pause => {
                            if s.block_current() {
                                s.switch();
                            }
                        }
                        4 if can_pause => {
                            if s.sleep_current(now + pick as u64 % 20) {
                                s.switch();
                            }
                        }
                        5 => {
                            let id = *s.threads.keys().nth(pick % s.len()).unwrap();
                            if id != IDLE {
                                s.wake(id);
                            }
                        }
                        _ => {
                            now += 1;
                            s.advance_clock(now);
                            s.switch();
                        }
                    }
                    assert_eq!(s.ready.capacity(), capacity);
                }
            }
            check(&s);
        }
    }
}
