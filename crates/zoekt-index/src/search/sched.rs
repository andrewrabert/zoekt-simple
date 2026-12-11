//! Go multiScheduler, sema, process and deadlineTimer: admission of searches
//! to a bounded number of concurrent slots, and the cooperative downgrade of
//! long-running interactive searches to the batch queue.

use std::num::NonZeroUsize;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::error::SearchError;
use crate::{ContextError, Deadline, SchedulingClass, SearchContext};

/// A counting semaphore (golang.org/x/sync/semaphore with weight 1).
#[derive(Debug)]
pub(crate) struct Semaphore {
    available: Mutex<usize>,
    released: Condvar,
}

/// One slot of a [`Semaphore`], given back when dropped.
#[derive(Debug)]
pub(crate) struct Permit<'s>(&'s Semaphore);

/// The interactive and batch queues, plus the single health-check slot.
#[derive(Debug)]
pub(crate) struct Scheduler {
    interactive: Semaphore,
    batch: Semaphore,
    health_check: Semaphore,
    interactive_duration: Duration,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum YieldState {
    /// Running in the interactive queue until `deadline`, then moving to
    /// the batch queue at the next yield.
    Interactive { deadline: Instant },
    /// Never yields (again).
    Yielded,
}

#[derive(Debug)]
enum PermitSlot<'s> {
    Held(#[expect(dead_code, reason = "held until the search ends")] Permit<'s>),
    Released,
}

/// How a search waits for its scheduling slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Admission {
    /// Rejected with [`SearchError::Overloaded`] once half of the remaining
    /// time has passed (Go withAdmissionDeadline).
    Shed,
    /// Waits as long as the context allows (List).
    Wait,
    /// Bypasses the queues and runs one at a time (Go WithHealthCheck).
    HealthCheck,
}

/// A running search holding a slot of the scheduler.
#[derive(Debug)]
pub(crate) struct Process<'s> {
    scheduler: &'s Scheduler,
    permit: PermitSlot<'s>,
    state: YieldState,
}

impl Semaphore {
    /// How often a waiting acquire looks for a canceled context, since a
    /// context cannot wake the waiter itself.
    const CANCEL_POLL: Duration = Duration::from_millis(10);

    pub(crate) fn new(capacity: NonZeroUsize) -> Semaphore {
        Semaphore {
            available: Mutex::new(capacity.get()),
            released: Condvar::new(),
        }
    }

    /// Waits for a free slot. Fails with the context's error once `ctx` is
    /// done, and with [`SearchError::Overloaded`] once `admission` has
    /// passed while `ctx` is still live.
    pub(crate) fn acquire(
        &self,
        ctx: &SearchContext,
        admission: Deadline,
    ) -> Result<Permit<'_>, SearchError> {
        let mut available = self
            .available
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            // A done context wins over a free slot, as in x/sync/semaphore.
            ctx.check()?;
            let now = Instant::now();
            if let Deadline::At(limit) = admission
                && now >= limit
            {
                return Err(SearchError::Overloaded);
            }
            if *available > 0 {
                *available -= 1;
                return Ok(Permit(self));
            }

            let mut wake = now + Self::CANCEL_POLL;
            if let Deadline::At(limit) = admission {
                wake = wake.min(limit);
            }
            if let Deadline::At(deadline) = ctx.deadline() {
                wake = wake.min(deadline);
            }
            available = self
                .released
                .wait_timeout(available, wake.saturating_duration_since(now))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut available = self
            .0
            .available
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *available += 1;
        drop(available);
        self.0.released.notify_one();
    }
}

impl Scheduler {
    /// Interactive capacity `capacity`, batch capacity a quarter of it (at
    /// least one), and a 5 second interactive time slice: Go's defaults with
    /// no ZOEKTSCHED tuneables.
    pub(crate) fn new(capacity: NonZeroUsize) -> Scheduler {
        let batch = NonZeroUsize::new(capacity.get() / 4).unwrap_or(NonZeroUsize::MIN);
        Scheduler {
            interactive: Semaphore::new(capacity),
            batch: Semaphore::new(batch),
            health_check: Semaphore::new(NonZeroUsize::MIN),
            interactive_duration: Duration::from_secs(5),
        }
    }

    pub(crate) fn acquire(
        &self,
        ctx: &SearchContext,
        class: SchedulingClass,
        admission: Admission,
    ) -> Result<Process<'_>, SearchError> {
        let admission = match admission {
            Admission::HealthCheck => {
                let permit = self.health_check.acquire(ctx, Deadline::Unbounded)?;
                return Ok(Process {
                    scheduler: self,
                    permit: PermitSlot::Held(permit),
                    state: YieldState::Yielded,
                });
            }
            Admission::Wait => Deadline::Unbounded,
            Admission::Shed => match ctx.deadline() {
                Deadline::Unbounded => Deadline::Unbounded,
                Deadline::At(deadline) => {
                    let now = Instant::now();
                    Deadline::At(now + deadline.saturating_duration_since(now) / 2)
                }
            },
        };

        match class {
            // Batch requests never take interactive capacity and have no
            // time slice to yield.
            SchedulingClass::Batch => {
                let permit = self.batch.acquire(ctx, admission)?;
                Ok(Process {
                    scheduler: self,
                    permit: PermitSlot::Held(permit),
                    state: YieldState::Yielded,
                })
            }
            SchedulingClass::Interactive => {
                let permit = self.interactive.acquire(ctx, admission)?;
                Ok(Process {
                    scheduler: self,
                    permit: PermitSlot::Held(permit),
                    state: YieldState::Interactive {
                        deadline: Instant::now() + self.interactive_duration,
                    },
                })
            }
        }
    }
}

impl Process<'_> {
    /// Once the interactive time slice is used up, gives back the
    /// interactive slot and waits for a batch slot. This happens at most
    /// once, even if waiting fails; after a failure the process holds no slot.
    pub(crate) fn yield_now(&mut self, ctx: &SearchContext) -> Result<(), ContextError> {
        let YieldState::Interactive { deadline } = self.state else {
            return Ok(());
        };
        if Instant::now() < deadline {
            return Ok(());
        }
        self.state = YieldState::Yielded;
        self.permit = PermitSlot::Released;

        match self.scheduler.batch.acquire(ctx, Deadline::Unbounded) {
            Ok(permit) => {
                self.permit = PermitSlot::Held(permit);
                Ok(())
            }
            Err(SearchError::Context(err)) => Err(err),
            // An unbounded admission is never shed, and acquiring a slot
            // fails for no other reason.
            Err(_) => Err(ContextError::Canceled),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::NanoDuration;

    fn capacity(n: usize) -> NonZeroUsize {
        NonZeroUsize::new(n).unwrap()
    }

    /// An admission deadline that only a full queue reaches.
    fn soon() -> Deadline {
        Deadline::At(Instant::now() + Duration::from_millis(30))
    }

    #[test]
    fn semaphore_grants_up_to_capacity_then_sheds_at_admission_deadline() {
        let semaphore = Semaphore::new(capacity(2));
        let ctx = SearchContext::background();
        let _first = semaphore.acquire(&ctx, Deadline::Unbounded).unwrap();
        let _second = semaphore.acquire(&ctx, Deadline::Unbounded).unwrap();
        assert!(matches!(
            semaphore.acquire(&ctx, soon()),
            Err(SearchError::Overloaded)
        ));
    }

    #[test]
    fn dropping_a_permit_frees_its_slot() {
        let semaphore = Semaphore::new(capacity(1));
        let ctx = SearchContext::background();
        drop(semaphore.acquire(&ctx, Deadline::Unbounded).unwrap());
        assert!(semaphore.acquire(&ctx, soon()).is_ok());
    }

    #[test]
    fn passed_admission_deadline_sheds_even_with_a_free_slot() {
        let semaphore = Semaphore::new(capacity(1));
        let ctx = SearchContext::background();
        assert!(matches!(
            semaphore.acquire(&ctx, Deadline::At(Instant::now())),
            Err(SearchError::Overloaded)
        ));
    }

    #[test]
    fn done_context_wins_over_a_free_slot() {
        let semaphore = Semaphore::new(capacity(1));
        let ctx = SearchContext::background().with_cancel();
        ctx.cancel();
        assert!(matches!(
            semaphore.acquire(&ctx, Deadline::Unbounded),
            Err(SearchError::Context(ContextError::Canceled))
        ));
    }

    #[test]
    fn waiting_acquire_fails_when_context_deadline_passes() {
        let semaphore = Semaphore::new(capacity(1));
        let _held = semaphore
            .acquire(&SearchContext::background(), Deadline::Unbounded)
            .unwrap();
        let ctx = SearchContext::background().with_timeout(NanoDuration(20_000_000));
        assert!(matches!(
            semaphore.acquire(&ctx, Deadline::Unbounded),
            Err(SearchError::Context(ContextError::DeadlineExceeded))
        ));
    }

    #[test]
    fn waiting_acquire_wakes_when_a_permit_is_released() {
        let semaphore = Semaphore::new(capacity(1));
        let held = semaphore
            .acquire(&SearchContext::background(), Deadline::Unbounded)
            .unwrap();
        std::thread::scope(|scope| {
            let waiter = scope.spawn(|| {
                semaphore
                    .acquire(&SearchContext::background(), Deadline::Unbounded)
                    .map(drop)
                    .is_ok()
            });
            std::thread::sleep(Duration::from_millis(20));
            drop(held);
            assert!(waiter.join().unwrap());
        });
    }

    #[test]
    fn batch_capacity_is_a_quarter_of_interactive_with_at_least_one() {
        let ctx = SearchContext::background();
        let scheduler = Scheduler::new(capacity(8));
        let _a = scheduler.batch.acquire(&ctx, Deadline::Unbounded).unwrap();
        let _b = scheduler.batch.acquire(&ctx, Deadline::Unbounded).unwrap();
        assert!(matches!(
            scheduler.batch.acquire(&ctx, soon()),
            Err(SearchError::Overloaded)
        ));

        let small = Scheduler::new(capacity(1));
        let _only = small.batch.acquire(&ctx, Deadline::Unbounded).unwrap();
        assert!(small.batch.acquire(&ctx, soon()).is_err());
    }

    #[test]
    fn batch_searches_do_not_take_interactive_capacity() {
        let ctx = SearchContext::background();
        let scheduler = Scheduler::new(capacity(1));
        let _batch = scheduler
            .acquire(&ctx, SchedulingClass::Batch, Admission::Wait)
            .unwrap();
        let interactive = scheduler.acquire(&ctx, SchedulingClass::Interactive, Admission::Wait);
        assert!(interactive.is_ok());
    }

    #[test]
    fn shed_admission_gives_up_after_half_the_remaining_time() {
        let scheduler = Scheduler::new(capacity(1));
        let background = SearchContext::background();
        let _busy = scheduler
            .acquire(&background, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        let ctx = background.with_timeout(NanoDuration(200_000_000));
        let start = Instant::now();
        let shed = scheduler.acquire(&ctx, SchedulingClass::Interactive, Admission::Shed);
        assert!(matches!(shed, Err(SearchError::Overloaded)));
        assert!(start.elapsed() < Duration::from_millis(190));
        assert_eq!(ctx.check(), Ok(()));
    }

    #[test]
    fn health_checks_bypass_full_queues_one_at_a_time() {
        let scheduler = Scheduler::new(capacity(1));
        let ctx = SearchContext::background();
        let _busy = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        let _check = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::HealthCheck)
            .unwrap();
        assert!(matches!(
            scheduler.health_check.acquire(&ctx, soon()),
            Err(SearchError::Overloaded)
        ));
    }

    #[test]
    fn interactive_process_keeps_its_slot_within_its_time_slice() {
        let scheduler = Scheduler::new(capacity(1));
        let ctx = SearchContext::background();
        let mut process = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        assert_eq!(process.yield_now(&ctx), Ok(()));
        assert!(matches!(process.state, YieldState::Interactive { .. }));
        assert!(scheduler.interactive.acquire(&ctx, soon()).is_err());
    }

    #[test]
    fn interactive_process_moves_to_batch_queue_after_its_time_slice() {
        let scheduler = Scheduler {
            interactive_duration: Duration::ZERO,
            ..Scheduler::new(capacity(4))
        };
        let ctx = SearchContext::background();
        let mut process = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        assert_eq!(process.yield_now(&ctx), Ok(()));
        assert_eq!(process.state, YieldState::Yielded);
        assert!(matches!(process.permit, PermitSlot::Held(_)));
        // The batch queue (capacity 1) is now taken by the process.
        assert!(scheduler.batch.acquire(&ctx, soon()).is_err());
        // Yielding again is a no-op.
        assert_eq!(process.yield_now(&ctx), Ok(()));
    }

    #[test]
    fn yield_with_done_context_leaves_the_process_without_a_slot() {
        let scheduler = Scheduler {
            interactive_duration: Duration::ZERO,
            ..Scheduler::new(capacity(1))
        };
        let ctx = SearchContext::background().with_cancel();
        let mut process = scheduler
            .acquire(&ctx, SchedulingClass::Interactive, Admission::Wait)
            .unwrap();
        ctx.cancel();
        assert_eq!(process.yield_now(&ctx), Err(ContextError::Canceled));
        assert!(matches!(process.permit, PermitSlot::Released));
        let background = SearchContext::background();
        assert!(scheduler.interactive.acquire(&background, soon()).is_ok());
    }

    #[test]
    fn batch_process_never_yields() {
        let scheduler = Scheduler {
            interactive_duration: Duration::ZERO,
            ..Scheduler::new(capacity(4))
        };
        let ctx = SearchContext::background();
        let mut process = scheduler
            .acquire(&ctx, SchedulingClass::Batch, Admission::Wait)
            .unwrap();
        assert_eq!(process.state, YieldState::Yielded);
        assert_eq!(process.yield_now(&ctx), Ok(()));
    }
}
