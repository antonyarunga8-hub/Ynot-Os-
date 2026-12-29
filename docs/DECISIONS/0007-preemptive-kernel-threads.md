# 0007: Preemptive kernel threads and two kinds of lock

**Status:** Accepted, 2026-12-29

## Context

M3 needs several tasks to share one processor. Kernel code must stay correct when it can be interrupted, and switched out, almost anywhere.

## Decision

- Preempt kernel threads, not just future user programs. One long kernel operation should not freeze everything else.
- Schedule by simple round robin until there is a real workload to measure.
- Make the default lock turn preemption off, and provide a second kind that also masks interrupts. Forbid blocking while holding either, and check that at run time.
- Keep the scheduling policy apart from the switching code, so that it can be tested on the host.

## Consequences

- With one processor, no lock is ever contended, so priority inversion and deadlock between lock holders cannot happen.
- Long work under a lock delays every other thread. Drawing the log on screen is the worst case today.
- A second processor will make locks contended and will need a new decision.
- Interactive use will eventually need priorities or fairness by time used.
