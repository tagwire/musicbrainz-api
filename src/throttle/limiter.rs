//! Slot-based limiter with adaptive interval (ADR-014 levels 1 and 3, ADR-024).
//!
//! Pure logic: every method takes the current instant as a parameter, so the
//! limiter is fully testable with a simulated clock.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Settings of a limiter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LimiterConfig {
    /// Nominal interval between two slots.
    pub(crate) base_interval: Duration,
    /// Upper bound of the interval after slow-downs.
    pub(crate) max_interval: Duration,
    /// Consecutive successes needed to halve the interval.
    pub(crate) recover_after: u32,
}

impl Default for LimiterConfig {
    fn default() -> Self {
        Self {
            base_interval: Duration::from_millis(1100),
            max_interval: Duration::from_secs(8),
            recover_after: 10,
        }
    }
}

/// What a policy asks the limiter to do after a response.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Adjust {
    /// The budget was exceeded: slow down; nobody may send before `min_wait`.
    SlowDown { min_wait: Option<Duration> },
    /// The request went through within budget.
    Success,
}

/// Outcome of a response, as seen by a [`Policy`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Outcome {
    pub(crate) status: u16,
    pub(crate) retry_after: Option<Duration>,
}

/// Server-specific interpretation of responses.
pub(crate) trait Policy: Send + Sync {
    fn on_outcome(&self, outcome: Outcome) -> Adjust;
}

/// Whether the limiter currently runs at its nominal interval.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ThrottleMode {
    /// Running at the configured interval.
    Nominal,
    /// Slowed down after rate-limit responses.
    Slowed,
}

/// Observable state of the rate limiter shared by all clients of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThrottleStats {
    /// Reservations currently waiting for their slot.
    pub queued: usize,
    /// Current interval between two requests.
    pub interval: Duration,
    /// Nominal or slowed down.
    pub mode: ThrottleMode,
    /// Rate-limit responses received since the limiter was created.
    pub rate_limited_total: u64,
    /// Cumulated waiting time imposed on requests.
    pub waited_total: Duration,
}

/// Change of interval caused by [`Limiter::record`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transition {
    Unchanged,
    SlowedDown { new_interval: Duration },
    Recovered { new_interval: Duration },
}

#[derive(Debug)]
struct State {
    config: LimiterConfig,
    interval: Duration,
    /// Earliest instant of the next slot; `None` before the first reservation.
    next_slot: Option<Instant>,
    success_streak: u32,
    rate_limited_total: u64,
    waited_total: Duration,
}

/// Rate limiter: hands out slots in arrival order, spaced by the current interval.
#[derive(Debug)]
pub(crate) struct Limiter {
    state: Mutex<State>,
    queued: AtomicUsize,
}

/// A reserved slot. Dropping it (sent, or cancelled task) releases its place
/// in the queue count; the slot itself is never given back, so a cancelled
/// task leads to under-use, never to excess.
#[derive(Debug)]
pub(crate) struct Reservation {
    limiter: Arc<Limiter>,
    wait: Duration,
}

impl Reservation {
    /// Time to wait before sending.
    pub(crate) const fn wait(&self) -> Duration {
        self.wait
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.limiter.queued.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Limiter {
    pub(crate) fn new(config: LimiterConfig) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                config,
                interval: config.base_interval,
                next_slot: None,
                success_streak: 0,
                rate_limited_total: 0,
                waited_total: Duration::ZERO,
            }),
            queued: AtomicUsize::new(0),
        })
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // The critical sections cannot leave the state inconsistent, so a
        // poisoned lock is safe to reuse.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes the limiter at least as conservative as `config`.
    pub(crate) fn tighten(&self, config: LimiterConfig) {
        let mut st = self.lock();
        st.config.base_interval = st.config.base_interval.max(config.base_interval);
        st.config.max_interval = st
            .config
            .max_interval
            .max(config.max_interval)
            .max(st.config.base_interval);
        st.config.recover_after = st.config.recover_after.max(config.recover_after);
        st.interval = st.interval.max(st.config.base_interval);
    }

    /// Reserves the next free slot. The caller must wait `wait()` before sending.
    pub(crate) fn reserve(self: &Arc<Self>, now: Instant) -> Reservation {
        let wait = {
            let mut st = self.lock();
            let slot = st.next_slot.map_or(now, |next| next.max(now));
            st.next_slot = Some(add(slot, st.interval));
            let wait = slot.saturating_duration_since(now);
            st.waited_total = st.waited_total.saturating_add(wait);
            wait
        };
        self.queued.fetch_add(1, Ordering::Relaxed);
        Reservation {
            limiter: Arc::clone(self),
            wait,
        }
    }

    /// Applies a policy decision.
    pub(crate) fn record(&self, adjust: Adjust, now: Instant) -> Transition {
        let mut st = self.lock();
        match adjust {
            Adjust::SlowDown { min_wait } => {
                st.rate_limited_total = st.rate_limited_total.saturating_add(1);
                st.success_streak = 0;
                st.interval = st
                    .interval
                    .saturating_mul(2)
                    .min(st.config.max_interval)
                    .max(st.config.base_interval);
                // Nobody sends before one full (new) interval, nor before Retry-After.
                let earliest = add(now, st.interval.max(min_wait.unwrap_or(Duration::ZERO)));
                st.next_slot = Some(st.next_slot.map_or(earliest, |next| next.max(earliest)));
                Transition::SlowedDown {
                    new_interval: st.interval,
                }
            }
            Adjust::Success => {
                if st.interval <= st.config.base_interval {
                    st.success_streak = 0;
                    return Transition::Unchanged;
                }
                st.success_streak = st.success_streak.saturating_add(1);
                if st.success_streak < st.config.recover_after {
                    return Transition::Unchanged;
                }
                st.success_streak = 0;
                st.interval = st
                    .interval
                    .checked_div(2)
                    .unwrap_or(st.interval)
                    .max(st.config.base_interval);
                Transition::Recovered {
                    new_interval: st.interval,
                }
            }
        }
    }

    pub(crate) fn stats(&self) -> ThrottleStats {
        let st = self.lock();
        ThrottleStats {
            queued: self.queued.load(Ordering::Relaxed),
            interval: st.interval,
            mode: if st.interval > st.config.base_interval {
                ThrottleMode::Slowed
            } else {
                ThrottleMode::Nominal
            },
            rate_limited_total: st.rate_limited_total,
            waited_total: st.waited_total,
        }
    }
}

/// Bound used when `Instant + Duration` overflows: about one year.
const FAR_FUTURE: Duration = Duration::from_secs(31_536_000);

/// Saturating `Instant + Duration`: an overflow gives a far-future instant,
/// never an earlier one (which would let requests through).
fn add(t: Instant, d: Duration) -> Instant {
    t.checked_add(d)
        .or_else(|| t.checked_add(FAR_FUTURE))
        .unwrap_or(t)
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        reason = "tests"
    )]
    use super::*;

    const BASE: Duration = Duration::from_millis(1100);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn first_slot_is_immediate_then_spaced_fifo() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let waits: Vec<_> = (0..4).map(|_| l.reserve(t0).wait()).collect();
        assert_eq!(waits, vec![ms(0), BASE, BASE * 2, BASE * 3]);
    }

    #[test]
    fn idle_time_is_not_banked_no_burst() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        drop(l.reserve(t0));
        let later = t0 + Duration::from_secs(60);
        assert_eq!(l.reserve(later).wait(), ms(0));
        assert_eq!(l.reserve(later).wait(), BASE);
    }

    #[test]
    fn slow_down_doubles_up_to_cap_and_honours_retry_after() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let mut intervals = vec![];
        for _ in 0..5 {
            if let Transition::SlowedDown { new_interval } =
                l.record(Adjust::SlowDown { min_wait: None }, t0)
            {
                intervals.push(new_interval);
            }
        }
        assert_eq!(
            intervals,
            vec![ms(2200), ms(4400), ms(8000), ms(8000), ms(8000)]
        );
        l.record(
            Adjust::SlowDown {
                min_wait: Some(Duration::from_secs(30)),
            },
            t0,
        );
        assert_eq!(l.reserve(t0).wait(), Duration::from_secs(30));
        let s = l.stats();
        assert_eq!(s.mode, ThrottleMode::Slowed);
        assert_eq!(s.rate_limited_total, 6);
    }

    /// ADR-024: from 8 s back to nominal by halving every 10 successes, in ≤ 3 min.
    #[test]
    fn recovery_halves_every_ten_successes_within_three_minutes() {
        let l = Limiter::new(LimiterConfig::default());
        let mut now = Instant::now();
        for _ in 0..4 {
            l.record(Adjust::SlowDown { min_wait: None }, now);
        }
        let start = now;
        let mut steps = vec![];
        // Bounded, so that a broken recovery fails instead of hanging.
        for _ in 0..1_000 {
            if l.stats().mode == ThrottleMode::Nominal {
                break;
            }
            let r = l.reserve(now);
            now += r.wait();
            drop(r);
            if let Transition::Recovered { new_interval } = l.record(Adjust::Success, now) {
                steps.push(new_interval);
            }
        }
        assert_eq!(steps, vec![ms(4000), ms(2000), BASE]);
        assert!(now - start <= Duration::from_secs(180), "{:?}", now - start);
    }

    #[test]
    fn a_rate_limit_resets_the_success_streak() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        l.record(Adjust::SlowDown { min_wait: None }, t0);
        for _ in 0..9 {
            l.record(Adjust::Success, t0);
        }
        l.record(Adjust::SlowDown { min_wait: None }, t0);
        for _ in 0..9 {
            assert_eq!(l.record(Adjust::Success, t0), Transition::Unchanged);
        }
        assert_eq!(l.stats().interval, ms(4400));
        // Exactly the 10th consecutive success halves the interval.
        assert_eq!(
            l.record(Adjust::Success, t0),
            Transition::Recovered {
                new_interval: ms(2200)
            }
        );
    }

    #[test]
    fn queued_counts_live_reservations() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let a = l.reserve(t0);
        let b = l.reserve(t0);
        assert_eq!(l.stats().queued, 2);
        drop(a);
        drop(b);
        assert_eq!(l.stats().queued, 0);
        assert_eq!(l.stats().waited_total, BASE);
    }

    #[test]
    fn extreme_retry_after_saturates_without_panic() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        l.record(
            Adjust::SlowDown {
                min_wait: Some(Duration::MAX),
            },
            t0,
        );
        // The overflow saturates to the far future, never to "now".
        assert!(l.reserve(t0).wait() >= FAR_FUTURE);
        assert!(l.reserve(t0).wait() >= FAR_FUTURE);
    }

    #[test]
    fn starts_nominal() {
        let l = Limiter::new(LimiterConfig::default());
        let s = l.stats();
        assert_eq!(
            (s.mode, s.interval, s.queued),
            (ThrottleMode::Nominal, BASE, 0)
        );
        assert_eq!(
            l.record(Adjust::Success, Instant::now()),
            Transition::Unchanged
        );
    }

    #[test]
    fn tighten_keeps_the_most_conservative_settings() {
        let l = Limiter::new(LimiterConfig::default());
        l.tighten(LimiterConfig {
            base_interval: Duration::from_secs(2),
            ..LimiterConfig::default()
        });
        l.tighten(LimiterConfig::default());
        assert_eq!(l.stats().interval, Duration::from_secs(2));
    }

    proptest::proptest! {
        /// ADR-014: over any window W, sends ≤ ⌈W / interval⌉ + 1, whatever
        /// the arrival pattern and the slow-downs.
        #[test]
        fn never_exceeds_the_rate(
            arrivals in proptest::collection::vec(0u64..5_000, 1..200),
            slowdowns in proptest::collection::vec(proptest::bool::weighted(0.1), 200),
            window_ms in 500u64..20_000,
        ) {
            let l = Limiter::new(LimiterConfig::default());
            let t0 = Instant::now();
            let mut arrivals = arrivals;
            arrivals.sort_unstable();
            let mut sends = vec![];
            for (i, a) in arrivals.iter().enumerate() {
                let now = t0 + ms(*a);
                let r = l.reserve(now);
                let at = now + r.wait();
                sends.push(at);
                let adjust = if slowdowns[i % slowdowns.len()] {
                    Adjust::SlowDown { min_wait: None }
                } else {
                    Adjust::Success
                };
                l.record(adjust, at);
            }
            sends.sort_unstable();
            let w = ms(window_ms);
            let bound = usize::try_from(window_ms.div_ceil(1100)).unwrap() + 1;
            for (i, start) in sends.iter().enumerate() {
                let in_window = sends[i..].iter().take_while(|t| **t - *start < w).count();
                proptest::prop_assert!(in_window <= bound, "{} > {}", in_window, bound);
            }
        }
    }
}
