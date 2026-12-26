//! Slot-based limiter with adaptive interval and a circuit breaker for external saturation.
//!
//! Pure logic: every method takes the current instant as a parameter, so the
//! limiter is fully testable with a simulated clock.

use super::RateLimitScope;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Settings of a limiter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LimiterConfig {
    /// Nominal interval between two slots.
    pub(crate) base_interval: Duration,
    /// Upper bound of the interval after slow-downs.
    pub(crate) max_interval: Duration,
    /// Consecutive successes needed to halve the interval.
    pub(crate) recover_after: u32,
    /// A success this long after the last rate-limit response or the last
    /// step also halves the interval, whichever comes first.
    pub(crate) recover_quiet: Duration,
    /// Consecutive rate-limit responses received at `max_interval` that mean
    /// the saturation comes from elsewhere.
    pub(crate) saturation_threshold: u32,
    /// First spacing of probes while saturated; doubles on each refusal.
    pub(crate) probe_interval: Duration,
    /// Upper bound of the probe spacing.
    pub(crate) max_probe_interval: Duration,
}

impl LimiterConfig {
    /// The most conservative of two configurations, field by field.
    fn strictest(self, other: Self) -> Self {
        let base_interval = self.base_interval.max(other.base_interval);
        let probe_interval = self.probe_interval.max(other.probe_interval);
        Self {
            base_interval,
            max_interval: self.max_interval.max(other.max_interval).max(base_interval),
            recover_after: self.recover_after.max(other.recover_after),
            recover_quiet: self.recover_quiet.max(other.recover_quiet),
            saturation_threshold: self.saturation_threshold.min(other.saturation_threshold),
            probe_interval,
            max_probe_interval: self
                .max_probe_interval
                .max(other.max_probe_interval)
                .max(probe_interval),
        }
    }
}

impl Default for LimiterConfig {
    fn default() -> Self {
        Self {
            base_interval: super::DEFAULT_INTERVAL,
            max_interval: Duration::from_secs(8),
            recover_after: 10,
            recover_quiet: Duration::from_secs(15),
            saturation_threshold: 3,
            probe_interval: Duration::from_secs(30),
            max_probe_interval: Duration::from_secs(300),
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
    /// The server keeps refusing requests even at the slowest interval: the
    /// cause is external (other clients on the IP, server overload). Only
    /// spaced probe requests are sent until one goes through.
    Saturated,
}

/// Observable state of the rate limiter shared by all clients of a host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct ThrottleStats {
    /// Reservations currently waiting for their slot.
    pub queued: usize,
    /// Current spacing between two requests (the probe spacing when saturated).
    pub interval: Duration,
    /// Nominal, slowed down or saturated.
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
    /// The interval was widened.
    SlowedDown {
        previous_interval: Duration,
        new_interval: Duration,
    },
    /// A refusal left the interval as it was: the requests in its scope only
    /// wait for `pause`.
    Paused {
        pause: Duration,
    },
    Recovered {
        new_interval: Duration,
    },
    /// Entered, or stayed in, the saturated mode.
    Saturated {
        probe_interval: Duration,
    },
    /// A probe went through: back to the slowed mode.
    Desaturated,
}

/// Shortest period covered by a [`RefusalSummary`].
#[cfg(feature = "tracing")]
const SUMMARY_WINDOW: Duration = Duration::from_secs(120);

/// Refusals received since the first one not yet summarised.
#[cfg(feature = "tracing")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefusalSummary {
    pub(crate) refused: u64,
    /// Refused requests sent again so far.
    pub(crate) retried: u64,
    pub(crate) window: Duration,
}

/// Refusals being counted for the next [`RefusalSummary`].
#[cfg(feature = "tracing")]
#[derive(Debug, Clone, Copy)]
struct Tally {
    since: Instant,
    refused: u64,
    retried: u64,
}

#[derive(Debug)]
struct State {
    config: LimiterConfig,
    interval: Duration,
    /// Earliest instant of the next slot; `None` before the first reservation.
    next_slot: Option<Instant>,
    success_streak: u32,
    /// Last rate-limit response or interval step: the start of the quiet
    /// period that also allows a recovery step.
    last_change_at: Option<Instant>,
    /// Consecutive rate-limit responses received at `max_interval`.
    at_cap_streak: u32,
    /// `Some(spacing)` while saturated.
    probe: Option<Duration>,
    /// When the probe spacing last changed: refusals received sooner come
    /// from requests queued before, not from a new probe.
    probe_changed_at: Option<Instant>,
    rate_limited_total: u64,
    waited_total: Duration,
    /// Slots given back by reservations dropped before sending, as (next
    /// slot before, next slot after); reused once they end the queue.
    returned: Vec<(Option<Instant>, Instant)>,
    /// Earliest next slot set by a slowdown or a deferral: given-back slots
    /// never bring the next slot before it.
    floor: Option<Instant>,
    /// Total delay added to the queued slots by slowdowns and deferrals. A
    /// reservation records the value when it is made, and its slot moves
    /// by what was added since: the queue keeps its order and its spacing.
    shift: Duration,
    /// Slots reserved and not yet sent or dropped.
    pending: Vec<Pending>,
    next_pending: u64,
    // A server-wide pause must not inflate the IP interval.
    global: Option<(Instant, Duration)>,
    last_global: Option<Instant>,
    search_until: Option<Instant>,
    agents: Vec<(Option<String>, Instant)>,
    ip_until: Option<Instant>,
    /// Slots handed out while saturated, spaced for probes. After the
    /// saturation ends, new slots are placed between them, never closer
    /// than one interval to any of them.
    pinned: Vec<Instant>,
    /// Configurations of the live clients ([`Demand`]), by id. The limiter
    /// applies the strictest one.
    demands: Vec<(u64, LimiterConfig)>,
    next_demand: u64,
    /// `None` when no refusal is waiting to be summarised.
    #[cfg(feature = "tracing")]
    tally: Option<Tally>,
}

/// Answer of [`State::host_delay`].
#[derive(Debug, Clone, Copy)]
enum HostDelay {
    /// Every request to the host waits at least this long.
    Everyone(Duration),
    /// Only the requests in the scope of the refusal wait, for this long.
    Targeted(Duration),
}

/// A reserved slot waiting to be sent.
#[derive(Debug, Clone, Copy)]
struct Pending {
    id: u64,
    /// The slot when it was reserved.
    at: Instant,
    /// [`State::shift`] when it was reserved.
    mark: Duration,
}

impl Pending {
    /// The slot, moved by the shifts applied since the reservation.
    fn slot(self, shift: Duration) -> Instant {
        add(self.at, shift.saturating_sub(self.mark))
    }
}

/// Rate limiter: hands out slots in arrival order, spaced by the current interval.
#[derive(Debug)]
pub(crate) struct Limiter {
    state: Mutex<State>,
    queued: AtomicUsize,
    #[cfg(feature = "cross-process")]
    machine: std::sync::OnceLock<super::cross_process::SlotFile>,
}

/// A reserved slot. Dropping it releases its place in the queue count.
///
/// A reservation dropped without [`sent`](Self::sent) (a cancelled task, a
/// timeout around the request) gives its slot back, so that cancellations
/// do not leave dead time behind them. Only slots at the end of
/// the queue can be reused: the next slot moves back over the given-back
/// slots that end the queue, never over a reservation still held or sent.
/// Answer of [`Limiter::reserve_within`].
#[derive(Debug)]
pub(crate) enum Reserved {
    /// A slot, to wait for.
    Slot(Reservation),
    /// The slot would come at `max_wait` or later: nothing was taken.
    TooLate,
    /// Another process holds the machine-wide lock: nothing was taken; try
    /// again after the given pause.
    #[cfg(feature = "cross-process")]
    Busy(Duration),
}

#[cfg(test)]
impl Reserved {
    /// The slot, if one was given (tests).
    pub(crate) fn slot(self) -> Option<Reservation> {
        if let Self::Slot(r) = self {
            Some(r)
        } else {
            None
        }
    }
}

#[derive(Debug)]
pub(crate) struct Reservation {
    limiter: Arc<Limiter>,
    wait: Duration,
    /// Next slot before and after this reservation.
    taken: (Option<Instant>, Instant),
    /// This reservation's slot, if it was pinned (taken while saturated).
    pinned: Option<Instant>,
    /// Entry in [`State::pending`].
    id: u64,
    /// [`State::shift`] when the slot was reserved.
    mark: Duration,
    sent: bool,
}

impl Reservation {
    /// Time still to wait at `now`: zero once the slot is reached. A
    /// slowdown or a deferral after the reservation moves the slot later,
    /// together with the rest of the queue, so the reservation keeps its
    /// place.
    pub(crate) fn remaining(&self, now: Instant) -> Duration {
        let st = self.limiter.lock();
        st.pending
            .iter()
            .find(|p| p.id == self.id)
            .map_or(Duration::ZERO, |p| {
                p.slot(st.shift).saturating_duration_since(now)
            })
    }

    /// Time to wait before sending.
    pub(crate) const fn wait(&self) -> Duration {
        self.wait
    }

    /// The request is sent in this slot: the slot is used for good.
    pub(crate) fn sent(mut self) {
        self.sent = true;
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.limiter.queued.fetch_sub(1, Ordering::Relaxed);
        self.limiter.lock().pending.retain(|p| p.id != self.id);
        if !self.sent {
            self.limiter.give_back(self.taken, self.pinned, self.mark);
        }
    }
}

/// The settings a client asks of a limiter, for as long as the client
/// lives. Dropping it withdraws them: the limiter then applies the
/// strictest settings among the clients left.
#[derive(Debug)]
pub(crate) struct Demand {
    limiter: Arc<Limiter>,
    id: u64,
}

impl Demand {
    pub(crate) const fn limiter(&self) -> &Arc<Limiter> {
        &self.limiter
    }
}

impl Drop for Demand {
    fn drop(&mut self) {
        let mut st = self.limiter.lock();
        st.demands.retain(|(id, _)| *id != self.id);
        st.apply_demands();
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
                last_change_at: None,
                at_cap_streak: 0,
                probe: None,
                probe_changed_at: None,
                rate_limited_total: 0,
                waited_total: Duration::ZERO,
                returned: Vec::new(),
                pinned: Vec::new(),
                floor: None,
                shift: Duration::ZERO,
                pending: Vec::new(),
                next_pending: 0,
                global: None,
                last_global: None,
                search_until: None,
                agents: Vec::new(),
                ip_until: None,
                demands: Vec::new(),
                next_demand: 0,
                #[cfg(feature = "tracing")]
                tally: None,
            }),
            queued: AtomicUsize::new(0),
            #[cfg(feature = "cross-process")]
            machine: std::sync::OnceLock::new(),
        })
    }

    /// Shares the slots with the other processes of the machine through
    /// `file`. The first call wins: the limiter is shared by every client of
    /// its host, so a later client asking for another file keeps the first
    /// one (with a `tracing` warning), and its requests stay in the same
    /// rate. Returns the file in use.
    #[cfg(feature = "cross-process")]
    pub(crate) fn coordinate(&self, file: super::cross_process::SlotFile) -> &std::path::Path {
        let wanted = file.path().to_path_buf();
        let used = self.machine.get_or_init(|| file).path();
        if used != wanted {
            #[cfg(feature = "tracing")]
            tracing::warn!(
                target: "musicbrainz_api::throttle",
                path = %used.display(),
                ignored = %wanted.display(),
                "cross-process coordination already uses another file for this host"
            );
        }
        used
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        // The critical sections cannot leave the state inconsistent, so a
        // poisoned lock is safe to reuse.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Registers the settings of a client for as long as the returned
    /// [`Demand`] lives. The limiter applies the strictest settings among
    /// its live demands: one client cannot loosen what another asked, and
    /// the settings of a dropped client stop applying.
    pub(crate) fn join(self: &Arc<Self>, config: LimiterConfig) -> Demand {
        let mut st = self.lock();
        let id = st.next_demand;
        st.next_demand = st.next_demand.wrapping_add(1);
        st.demands.push((id, config));
        st.apply_demands();
        drop(st);
        Demand {
            limiter: Arc::clone(self),
            id,
        }
    }

    /// Reserves the next free slot for a request that is sent in it:
    /// dropping the reservation keeps the slot taken (tests).
    #[cfg(test)]
    pub(crate) fn reserve(self: &Arc<Self>, now: Instant) -> Reservation {
        let mut r = self
            .reserve_within(now, SystemTime::now(), Duration::MAX)
            .slot()
            .unwrap_or_else(|| unreachable!("no slot is beyond Duration::MAX"));
        r.sent = true;
        self.lock().pending.retain(|p| p.id != r.id);
        r
    }

    /// Reserves the next free slot if the wait is shorter than `max_wait`;
    /// otherwise takes nothing and returns [`Reserved::TooLate`]. A refused reservation
    /// must not push the next slot back: requests failing at once on their
    /// deadline would otherwise lock the limiter out for good. `wall` is the
    /// clock of the machine-wide coordination.
    pub(crate) fn reserve_within(
        self: &Arc<Self>,
        now: Instant,
        wall: SystemTime,
        max_wait: Duration,
    ) -> Reserved {
        let (local, spacing, taken, pinned, id, mark) = {
            let mut st = self.lock();
            st.expire_global(now);
            // Given-back slots already in the past cannot end the queue any more.
            st.returned.retain(|(_, next)| *next > now);
            let interval = st.interval;
            // Slots more than one interval in the past cannot conflict any more.
            st.pinned.retain(|p| add(*p, interval) > now);
            let previous = st.next_slot;
            let slot = st.clear_of_pinned(previous.map_or(now, |next| next.max(now)));
            let local = slot.saturating_duration_since(now);
            if local >= max_wait && !local.is_zero() {
                return Reserved::TooLate;
            }
            let next = add(slot, st.spacing());
            st.next_slot = Some(next);
            let pinned = st.probe.is_some().then_some(slot);
            if let Some(p) = pinned {
                st.pinned.push(p);
            }
            // Registered now, so that a slowdown before the end of the
            // reservation moves this slot too.
            let id = st.next_pending;
            st.next_pending = st.next_pending.wrapping_add(1);
            let mark = st.shift;
            st.pending.push(Pending { id, at: slot, mark });
            (local, st.spacing(), (previous, next), pinned, id, mark)
        };
        // The machine-wide slot is taken outside the lock (file I/O).
        #[cfg(feature = "cross-process")]
        let wait = {
            use super::cross_process::{LOCK_RETRY, Machine};
            match self
                .machine
                .get()
                .map_or(Machine::Off, |m| m.reserve(now, wall, spacing, max_wait))
            {
                Machine::Wait(machine) => machine.max(local),
                Machine::Off => local,
                Machine::Busy => {
                    self.take_back(taken, pinned, id);
                    return Reserved::Busy(LOCK_RETRY);
                }
            }
        };
        #[cfg(not(feature = "cross-process"))]
        let wait = {
            let _ = (wall, spacing);
            local
        };
        if wait >= max_wait && !wait.is_zero() {
            // Refused by the machine-wide slot.
            self.take_back(taken, pinned, id);
            return Reserved::TooLate;
        }
        {
            let mut st = self.lock();
            st.waited_total = st.waited_total.saturating_add(wait);
            // The machine-wide slot may come later than the local one.
            let at = add(now, wait);
            if let Some(p) = st.pending.iter_mut().find(|p| p.id == id) {
                p.at = p.at.max(at);
            }
        }
        self.queued.fetch_add(1, Ordering::Relaxed);
        Reserved::Slot(Reservation {
            limiter: Arc::clone(self),
            wait,
            taken,
            pinned,
            id,
            mark,
            sent: false,
        })
    }

    /// Gives back a local slot the machine-wide coordination did not
    /// confirm, unless another reservation came after it.
    fn take_back(&self, taken: (Option<Instant>, Instant), pinned: Option<Instant>, id: u64) {
        let mut st = self.lock();
        st.pending.retain(|p| p.id != id);
        let (previous, next) = taken;
        if st.next_slot == Some(next) {
            st.next_slot = previous;
        }
        st.unpin(pinned);
    }

    /// Takes back the slot of a reservation dropped before sending. While
    /// the next slot is the end of a given-back slot, it moves back to that
    /// slot's start. A slot followed by a held or sent reservation stays
    /// taken, as does one shifted by a slowdown: under-use, never excess.
    fn give_back(
        &self,
        taken: (Option<Instant>, Instant),
        pinned: Option<Instant>,
        mark: Duration,
    ) {
        let mut st = self.lock();
        // The queue may have moved since the reservation, its probe slot too.
        let moved = st.shift.saturating_sub(mark);
        if st.unpin(pinned.map(|p| add(p, moved))).is_none() {
            st.unpin(pinned);
        }
        let taken = (taken.0.map(|p| add(p, moved)), add(taken.1, moved));
        st.returned.push(taken);
        while let Some(i) = st
            .returned
            .iter()
            .position(|(_, next)| Some(*next) == st.next_slot)
        {
            let (previous, _) = st.returned.swap_remove(i);
            st.next_slot = match (previous, st.floor) {
                (Some(p), Some(f)) => Some(p.max(f)),
                (p, f) => p.or(f),
            };
        }
    }

    /// Nobody sends before `until` (wall clock), for instance to honour a
    /// server delay stored before a restart. `now` and `wall` are the same
    /// moment on the two clocks. A moment in the past changes nothing; a
    /// later slot already reserved stays. This is not a rate-limit
    /// response: the interval, the saturation state and the statistics do
    /// not change. A moment more than [`MAX_DEFERRAL`] ahead is brought
    /// back to it.
    pub(crate) fn defer_until(&self, now: Instant, wall: SystemTime, until: SystemTime) {
        let Ok(mut delay) = until.duration_since(wall) else {
            return;
        };
        if delay > MAX_DEFERRAL {
            #[cfg(feature = "tracing")]
            tracing::warn!(
                target: "musicbrainz_api::throttle",
                requested_s = delay.as_secs(),
                applied_s = MAX_DEFERRAL.as_secs(),
                "a deferral beyond one hour is capped"
            );
            delay = MAX_DEFERRAL;
        }
        let earliest = add(now, delay);
        self.lock().hold(now, earliest);
    }

    /// Scope-specific pauses do not take a host slot.
    pub(crate) fn paused(
        &self,
        now: Instant,
        search: bool,
        agent: Option<&str>,
    ) -> Option<(RateLimitScope, Duration)> {
        let st = self.lock();
        if let Some((_, end)) = st
            .agents
            .iter()
            .find(|(ua, end)| ua.as_deref() == agent && *end > now)
        {
            return Some((
                RateLimitScope::UserAgent,
                end.saturating_duration_since(now),
            ));
        }
        st.search_until
            .filter(|end| search && *end > now)
            .map(|end| (RateLimitScope::Search, end.saturating_duration_since(now)))
    }

    /// Applies a policy decision.
    pub(crate) fn record(&self, adjust: Adjust, now: Instant) -> Transition {
        self.record_scoped(adjust, now, RateLimitScope::Unknown, None)
    }

    pub(crate) fn record_scoped(
        &self,
        adjust: Adjust,
        now: Instant,
        scope: RateLimitScope,
        agent: Option<&str>,
    ) -> Transition {
        let mut st = self.lock();
        // A late response from an earlier slot cannot cancel a pause.
        if let (Adjust::Success, Some((until, _))) = (adjust, st.global) {
            if now < until {
                return Transition::Unchanged;
            }
            st.global = None;
            st.last_global = None;
        }
        match adjust {
            Adjust::SlowDown { min_wait } => {
                st.rate_limited_total = st.rate_limited_total.saturating_add(1);
                if scope == RateLimitScope::Global {
                    return st.pause_global(now, min_wait.unwrap_or_default());
                }
                let min_wait = match st.host_delay(now, scope, agent, min_wait.unwrap_or_default())
                {
                    HostDelay::Everyone(wait) => wait,
                    HostDelay::Targeted(pause) => return Transition::Paused { pause },
                };
                st.success_streak = 0;
                st.last_change_at = Some(now);
                let previous_interval = st.interval;
                let was_at_cap = st.interval >= st.config.max_interval;
                st.interval = st
                    .interval
                    .saturating_mul(2)
                    .min(st.config.max_interval)
                    .max(st.config.base_interval);
                let transition = if let Some(probe) = st.probe {
                    // Still refused while saturated: space the probes further,
                    // at most once per probe spacing. Refusals arriving sooner
                    // answer requests queued before the last change.
                    let due = st
                        .probe_changed_at
                        .is_none_or(|at| now.saturating_duration_since(at) >= probe);
                    if due {
                        let longer = probe
                            .saturating_mul(2)
                            .min(st.config.max_probe_interval)
                            .max(st.config.probe_interval);
                        st.probe = Some(longer);
                        st.probe_changed_at = Some(now);
                    }
                    Transition::Saturated {
                        probe_interval: st.spacing(),
                    }
                } else if was_at_cap {
                    st.at_cap_streak = st.at_cap_streak.saturating_add(1);
                    if st.at_cap_streak >= st.config.saturation_threshold {
                        st.at_cap_streak = 0;
                        st.probe = Some(st.config.probe_interval);
                        st.probe_changed_at = Some(now);
                        Transition::Saturated {
                            probe_interval: st.config.probe_interval,
                        }
                    } else {
                        Transition::Paused {
                            pause: st.spacing().max(min_wait),
                        }
                    }
                } else {
                    st.at_cap_streak = 0;
                    Transition::SlowedDown {
                        previous_interval,
                        new_interval: st.interval,
                    }
                };
                // Nobody sends before one full (new) spacing, nor before Retry-After.
                let earliest = add(now, st.spacing().max(min_wait));
                st.hold(now, earliest);
                transition
            }
            Adjust::Success if st.probe.is_some() => {
                // A probe went through: leave saturation, resume at the cap.
                st.probe = None;
                st.probe_changed_at = None;
                st.at_cap_streak = 0;
                st.success_streak = 0;
                st.last_change_at = Some(now);
                // The next slot was spaced for probes (up to 5 min): bring it
                // back to one interval, or no request with a shorter deadline
                // could ever get a slot.
                let resume = add(now, st.interval);
                st.next_slot = Some(st.next_slot.map_or(resume, |next| next.min(resume)));
                st.floor = st.floor.map(|f| f.min(resume));
                Transition::Desaturated
            }
            Adjust::Success => st.recover(now),
        }
    }

    /// Counts a response for the periodic summary. Returns the summary of the
    /// refusals counted before this response once their window is over. There
    /// is no timer: without a response, nothing is reported.
    #[cfg(feature = "tracing")]
    pub(crate) fn tally_response(&self, refused: bool, now: Instant) -> Option<RefusalSummary> {
        let mut st = self.lock();
        let summary = st.tally.and_then(|t| {
            let window = now.saturating_duration_since(t.since);
            (window >= SUMMARY_WINDOW).then_some(RefusalSummary {
                refused: t.refused,
                retried: t.retried,
                window,
            })
        });
        if summary.is_some() {
            st.tally = None;
        }
        if refused {
            let tally = st.tally.get_or_insert(Tally {
                since: now,
                refused: 0,
                retried: 0,
            });
            tally.refused = tally.refused.saturating_add(1);
        }
        summary
    }

    /// Counts a refused request being sent again.
    #[cfg(feature = "tracing")]
    pub(crate) fn tally_retry(&self) {
        if let Some(tally) = &mut self.lock().tally {
            // A retry may belong to a refusal already summarised.
            tally.retried = tally.retried.saturating_add(1).min(tally.refused);
        }
    }

    pub(crate) fn stats(&self) -> ThrottleStats {
        let st = self.lock();
        ThrottleStats {
            queued: self.queued.load(Ordering::Relaxed),
            interval: st
                .global
                .map_or(st.spacing(), |(_, gap)| gap.max(st.spacing())),
            mode: if st.probe.is_some() {
                ThrottleMode::Saturated
            } else if st.global.is_some() || st.interval > st.config.base_interval {
                ThrottleMode::Slowed
            } else {
                ThrottleMode::Nominal
            },
            rate_limited_total: st.rate_limited_total,
            waited_total: st.waited_total,
        }
    }
}

impl State {
    /// Nobody sends before `end`. The queued slots move later by the same
    /// amount, so that the first one comes at `end`: the queue keeps its
    /// order and its spacing, and no reservation loses its place. New slots
    /// come after the queue.
    fn hold(&mut self, now: Instant, end: Instant) {
        let shift = self.shift;
        if let Some(first) = self.pending.iter().map(|p| p.slot(shift)).min() {
            let delta = end.saturating_duration_since(first);
            if !delta.is_zero() {
                self.shift = self.shift.saturating_add(delta);
                // The end of the queue and the given-back slots move with
                // it, so that a moved slot can still be given back.
                self.next_slot = self.next_slot.map(|n| add(n, delta));
                for (previous, next) in &mut self.returned {
                    *previous = previous.map(|p| add(p, delta));
                    *next = add(*next, delta);
                }
                // Probe slots still to come move with the queue.
                for p in &mut self.pinned {
                    if *p > now {
                        *p = add(*p, delta);
                    }
                }
            }
        }
        self.next_slot = Some(self.next_slot.map_or(end, |n| n.max(end)));
        self.floor = Some(self.floor.map_or(end, |f| f.max(end)));
    }

    fn recover(&mut self, now: Instant) -> Transition {
        self.at_cap_streak = 0;
        if self.interval <= self.config.base_interval {
            self.success_streak = 0;
            return Transition::Unchanged;
        }
        self.success_streak = self.success_streak.saturating_add(1);
        let quiet = self
            .last_change_at
            .is_some_and(|at| now.saturating_duration_since(at) >= self.config.recover_quiet);
        if self.ip_until.is_some_and(|end| now < end)
            || (self.success_streak < self.config.recover_after && !quiet)
        {
            return Transition::Unchanged;
        }
        self.success_streak = 0;
        self.last_change_at = Some(now);
        self.interval = self
            .interval
            .checked_div(2)
            .unwrap_or(self.interval)
            .max(self.config.base_interval);
        Transition::Recovered {
            new_interval: self.interval,
        }
    }

    // Forget the escalation after five quiet minutes. Preserve the reservation
    // floor, including any longer explicit server delay.
    fn expire_global(&mut self, now: Instant) {
        if self
            .last_global
            .is_some_and(|last| now.saturating_duration_since(last) >= Duration::from_secs(300))
        {
            self.global = None;
            self.last_global = None;
        }
    }

    fn pause_global(&mut self, now: Instant, retry_after: Duration) -> Transition {
        self.expire_global(now);
        self.last_global = Some(now);
        // Count one step per probe, even if several in-flight requests fail.
        let seconds = match self.global {
            Some((until, gap)) if now < until => gap.as_secs(),
            // MusicBrainz counts everyone's requests in windows of two
            // seconds, and refuses the rest of them once a window is full.
            // An even pause would come back at the same point of a later
            // window.
            None => 3,
            Some((_, gap)) => match gap.as_secs() {
                3 => 5,
                5 => 9,
                9 => 15,
                15 => 31,
                _ => 61,
            },
        };
        let gap = Duration::from_secs(seconds);
        let delay = gap.max(self.spacing());
        let end = add(now, delay.max(retry_after));
        let end = self.global.map_or(end, |(until, _)| end.max(until));
        self.global = Some((end, gap));
        self.hold(now, end);
        Transition::Paused {
            pause: end.saturating_duration_since(now),
        }
    }

    /// Apply a targeted suspension, or return the delay for a host-wide slowdown.
    fn host_delay(
        &mut self,
        now: Instant,
        scope: RateLimitScope,
        agent: Option<&str>,
        wait: Duration,
    ) -> HostDelay {
        match scope {
            RateLimitScope::Search => {
                let end = add(now, wait.max(Duration::from_secs(30)));
                let end = self.search_until.map_or(end, |old| old.max(end));
                self.search_until = Some(end);
                HostDelay::Targeted(end.saturating_duration_since(now))
            }
            RateLimitScope::UserAgent => {
                let mut end = add(now, wait.max(Duration::from_secs(300)));
                self.agents.retain(|(ua, until)| {
                    if ua.as_deref() == agent {
                        end = end.max(*until);
                        false
                    } else {
                        *until > now
                    }
                });
                self.agents.push((agent.map(str::to_owned), end));
                HostDelay::Targeted(end.saturating_duration_since(now))
            }
            RateLimitScope::Ip => {
                self.ip_until = Some(add(now, Duration::from_secs(60)));
                HostDelay::Everyone(wait)
            }
            // `Global` is handled by `pause_global`.
            RateLimitScope::Global | RateLimitScope::Unknown => HostDelay::Everyone(wait),
        }
    }

    /// Applies the strictest configuration of the live demands. Without any
    /// demand left, the last configuration stays until the next client.
    ///
    /// At the nominal interval, the limiter moves to the new one. When
    /// slowed down, the interval stays where it is within the new bounds,
    /// and recovery brings it back to the new nominal interval. Slots
    /// already reserved keep their spacing: under-use, never excess.
    fn apply_demands(&mut self) {
        let Some(config) = self
            .demands
            .iter()
            .map(|(_, c)| *c)
            .reduce(LimiterConfig::strictest)
        else {
            return;
        };
        let nominal = self.interval <= self.config.base_interval;
        self.config = config;
        self.interval = if nominal {
            config.base_interval
        } else {
            self.interval
                .clamp(config.base_interval, config.max_interval)
        };
    }

    /// Forgets a pinned slot that will not be used.
    fn unpin(&mut self, slot: Option<Instant>) -> Option<Instant> {
        let i = slot.and_then(|s| self.pinned.iter().position(|p| *p == s))?;
        Some(self.pinned.swap_remove(i))
    }

    /// The first instant at or after `slot` that is at least one interval
    /// away from every pinned slot. Each step moves past one pinned slot, so
    /// the loop ends.
    fn clear_of_pinned(&self, mut slot: Instant) -> Instant {
        for _ in 0..=self.pinned.len() {
            let conflict = self.pinned.iter().find(|p| gap(slot, **p) < self.interval);
            match conflict {
                Some(p) => slot = add(*p, self.interval),
                None => break,
            }
        }
        slot
    }

    /// Spacing of the next slots: the probe spacing while saturated.
    fn spacing(&self) -> Duration {
        self.probe.unwrap_or(self.interval)
    }
}

/// Time between two instants, in either order.
fn gap(a: Instant, b: Instant) -> Duration {
    a.saturating_duration_since(b)
        .max(b.saturating_duration_since(a))
}

/// Longest deferral [`Limiter::defer_until`] applies. A stored delay
/// beyond it is more likely a corrupt value or a clock error than a server
/// request: MusicBrainz asks for seconds.
const MAX_DEFERRAL: Duration = Duration::from_secs(3_600);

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

    const BASE: Duration = Duration::from_secs(2);

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn five_quiet_minutes_reset_global_backoff_but_not_retry_after() {
        let start = Instant::now();
        for (elapsed, expected) in [(299, 9), (300, 3)] {
            let l = Limiter::new(LimiterConfig::default());
            for t in [0, 3, 3 + elapsed] {
                l.record_scoped(
                    Adjust::SlowDown { min_wait: None },
                    start + Duration::from_secs(t),
                    RateLimitScope::Global,
                    None,
                );
            }
            assert_eq!(l.stats().interval, Duration::from_secs(expected));
        }
        let l = Limiter::new(LimiterConfig::default());
        l.record_scoped(
            Adjust::SlowDown {
                min_wait: Some(Duration::from_secs(400)),
            },
            start,
            RateLimitScope::Global,
            None,
        );
        assert_eq!(
            l.reserve(start + Duration::from_secs(300)).wait(),
            Duration::from_secs(100)
        );
    }

    /// Global, search and User-Agent refusals leave the interval alone and
    /// report how long the requests in their scope wait.
    #[test]
    fn scoped_refusals_report_a_pause() {
        let refuse = |l: &Limiter, scope, wait, now| {
            let adjust = Adjust::SlowDown {
                min_wait: Some(Duration::from_secs(wait)),
            };
            l.record_scoped(adjust, now, scope, Some("ua"))
        };
        let t0 = Instant::now();
        for (scope, wait, pause) in [
            (RateLimitScope::Global, 1, 3),
            (RateLimitScope::Global, 9, 9),
            (RateLimitScope::Search, 1, 30),
            (RateLimitScope::UserAgent, 1, 300),
        ] {
            let l = Limiter::new(LimiterConfig::default());
            assert_eq!(
                refuse(&l, scope, wait, t0),
                Transition::Paused {
                    pause: Duration::from_secs(pause)
                },
                "{scope:?}"
            );
            assert_eq!(l.lock().interval, BASE);
        }
        // A shorter refusal does not shorten the pause in place.
        let l = Limiter::new(LimiterConfig::default());
        refuse(&l, RateLimitScope::Search, 60, t0);
        assert_eq!(
            refuse(&l, RateLimitScope::Search, 1, t0 + Duration::from_secs(10)),
            Transition::Paused {
                pause: Duration::from_secs(50)
            }
        );
    }

    /// Requests in flight when the server became busy are refused together:
    /// one step of the back-off, not one each.
    #[test]
    fn refusals_during_a_global_pause_do_not_lengthen_the_next_one() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let refuse = |at| {
            l.record_scoped(
                Adjust::SlowDown { min_wait: None },
                at,
                RateLimitScope::Global,
                None,
            )
        };
        let pause = |ms| Transition::Paused {
            pause: Duration::from_millis(ms),
        };
        assert_eq!(refuse(t0), pause(3_000));
        assert_eq!(refuse(t0), pause(3_000));
        assert_eq!(refuse(t0 + ms(500)), pause(3_000));
        // The probe after the pause is refused too: the next step.
        assert_eq!(refuse(t0 + ms(3_500)), pause(5_000));
    }

    #[cfg(feature = "tracing")]
    #[test]
    fn refusals_are_summarised_once_per_window() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let at = |s| t0 + Duration::from_secs(s);
        assert_eq!(l.tally_response(false, t0), None);
        // A retry without a counted refusal is ignored.
        l.tally_retry();
        assert_eq!(l.tally_response(true, at(10)), None);
        l.tally_retry();
        assert_eq!(l.tally_response(true, at(20)), None);
        assert_eq!(l.tally_response(false, at(129)), None);
        // The refusal that ends a window belongs to the next one.
        assert_eq!(
            l.tally_response(true, at(130)),
            Some(RefusalSummary {
                refused: 2,
                retried: 1,
                window: Duration::from_secs(120),
            })
        );
        // Never more retries than refusals.
        l.tally_retry();
        l.tally_retry();
        assert_eq!(
            l.tally_response(false, at(300)),
            Some(RefusalSummary {
                refused: 1,
                retried: 1,
                window: Duration::from_secs(170),
            })
        );
        assert_eq!(l.tally_response(false, at(900)), None);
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
        let mut transitions = vec![];
        for _ in 0..3 {
            transitions.push(l.record(Adjust::SlowDown { min_wait: None }, t0));
        }
        assert_eq!(
            transitions,
            vec![
                Transition::SlowedDown {
                    previous_interval: BASE,
                    new_interval: ms(4000),
                },
                Transition::SlowedDown {
                    previous_interval: ms(4000),
                    new_interval: ms(8000),
                },
                // At the cap, a refusal no longer widens the interval.
                Transition::Paused { pause: ms(8000) },
            ]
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
        assert_eq!(s.rate_limited_total, 4);
    }

    fn slow_down(l: &Limiter, now: Instant) -> Transition {
        l.record(Adjust::SlowDown { min_wait: None }, now)
    }

    /// 3 consecutive refusals at the cap mean an external saturation.
    #[test]
    fn saturation_after_three_refusals_at_the_cap() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        for _ in 0..2 {
            slow_down(&l, t0); // 4 s, 8 s: reaching the cap
        }
        assert_eq!(slow_down(&l, t0), Transition::Paused { pause: ms(8000) });
        // A success at the cap resets the count of refusals at the cap.
        l.record(Adjust::Success, t0);
        assert_eq!(slow_down(&l, t0), Transition::Paused { pause: ms(8000) });
        assert_eq!(slow_down(&l, t0), Transition::Paused { pause: ms(8000) });
        assert_eq!(
            slow_down(&l, t0),
            Transition::Saturated {
                probe_interval: Duration::from_secs(30)
            }
        );
        let s = l.stats();
        assert_eq!(
            (s.mode, s.interval),
            (ThrottleMode::Saturated, Duration::from_secs(30))
        );
    }

    /// Live run of 2026-12-01: refusals of requests queued before
    /// the saturation arrive a few seconds apart; they must not space the
    /// probes further, otherwise the spacing reaches 5 min in 2 min.
    #[test]
    fn queued_refusals_do_not_accelerate_the_probe_back_off() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        for _ in 0..6 {
            slow_down(&l, t0);
        }
        // Refusals every 8 s for 29 s: still the first probe spacing.
        for k in 1..=3 {
            let t = t0 + Duration::from_secs(8 * k);
            assert_eq!(
                slow_down(&l, t),
                Transition::Saturated {
                    probe_interval: Duration::from_secs(30)
                }
            );
        }
        // A refusal one full spacing after entering saturation doubles it.
        assert_eq!(
            slow_down(&l, t0 + Duration::from_secs(30)),
            Transition::Saturated {
                probe_interval: Duration::from_secs(60)
            }
        );
    }

    /// While saturated, slots are probe-spaced; refusals space them
    /// further up to 5 min; the first success leaves saturation at the cap.
    #[test]
    fn probes_back_off_then_a_success_desaturates() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        for _ in 0..6 {
            slow_down(&l, t0);
        }
        assert_eq!(l.stats().mode, ThrottleMode::Saturated);
        // Two waiting requests: one probe every 30 s.
        let a = l.reserve(t0).wait();
        let b = l.reserve(t0).wait();
        assert_eq!(b.checked_sub(a), Some(Duration::from_secs(30)));
        // Each probe refused one full spacing later doubles the spacing.
        let mut now = t0;
        let probes: Vec<_> = (0..5)
            .map(|_| {
                now += l.stats().interval;
                match slow_down(&l, now) {
                    Transition::Saturated { probe_interval } => probe_interval.as_secs(),
                    other => unreachable!("{other:?}"),
                }
            })
            .collect();
        assert_eq!(probes, vec![60, 120, 240, 300, 300]);
        assert_eq!(l.record(Adjust::Success, now), Transition::Desaturated);
        let s = l.stats();
        assert_eq!((s.mode, s.interval), (ThrottleMode::Slowed, ms(8000)));
        // Saturation needs again 3 refusals at the cap.
        assert_eq!(slow_down(&l, t0), Transition::Paused { pause: ms(8000) });
    }

    /// From 8 s back to nominal in ≤ 1 min, each step taken after
    /// 15 s without a rate-limit response.
    #[test]
    fn recovery_from_the_cap_takes_under_a_minute() {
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
        assert_eq!(steps, vec![ms(4000), BASE]);
        assert!(now - start <= Duration::from_secs(60), "{:?}", now - start);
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
        assert_eq!(l.stats().interval, ms(8000));
        // Exactly the 10th consecutive success halves the interval.
        assert_eq!(
            l.record(Adjust::Success, t0),
            Transition::Recovered {
                new_interval: ms(4000)
            }
        );
    }

    /// A success 15 s after the last rate-limit response or the
    /// last step halves the interval, even with fewer than 10 successes.
    #[test]
    fn a_quiet_period_halves_the_interval() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        for _ in 0..4 {
            l.record(Adjust::SlowDown { min_wait: None }, t0);
        }
        let quiet = LimiterConfig::default().recover_quiet;
        let almost = quiet.checked_sub(ms(1)).unwrap();
        assert_eq!(
            l.record(Adjust::Success, t0 + almost),
            Transition::Unchanged
        );
        assert_eq!(
            l.record(Adjust::Success, t0 + quiet),
            Transition::Recovered {
                new_interval: ms(4000)
            }
        );
        // The step restarts the quiet period.
        let t1 = t0 + quiet;
        assert_eq!(
            l.record(Adjust::Success, t1 + almost),
            Transition::Unchanged
        );
        assert_eq!(
            l.record(Adjust::Success, t1 + quiet),
            Transition::Recovered {
                new_interval: ms(2000)
            }
        );
        // So does a rate-limit response.
        let t2 = t1 + quiet + ms(1);
        l.record(Adjust::SlowDown { min_wait: None }, t2);
        assert_eq!(
            l.record(Adjust::Success, t2 + almost),
            Transition::Unchanged
        );
        assert_eq!(
            l.record(Adjust::Success, t2 + quiet),
            Transition::Recovered {
                new_interval: ms(2000)
            }
        );
    }

    /// Leaving saturation restarts the quiet period: no immediate step.
    #[test]
    fn desaturation_restarts_the_quiet_period() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        while l.stats().mode != ThrottleMode::Saturated {
            slow_down(&l, t0);
        }
        let quiet = LimiterConfig::default().recover_quiet;
        let almost = quiet.checked_sub(ms(1)).unwrap();
        let t1 = t0 + quiet * 4;
        assert_eq!(l.record(Adjust::Success, t1), Transition::Desaturated);
        assert_eq!(
            l.record(Adjust::Success, t1 + almost),
            Transition::Unchanged
        );
        assert_eq!(
            l.record(Adjust::Success, t1 + quiet),
            Transition::Recovered {
                new_interval: ms(4000)
            }
        );
    }

    /// Leaving saturation brings the next slot back to one interval, not
    /// one probe spacing. (Live session of 2026-12-02: after a successful
    /// probe at a 240 s spacing, every request with the default 120 s
    /// deadline failed at once.)
    #[test]
    fn desaturation_brings_the_next_slot_back() {
        let l = Limiter::new(LimiterConfig::default());
        let mut now = Instant::now();
        while l.stats().mode != ThrottleMode::Saturated {
            slow_down(&l, now);
        }
        // Probes refused for a while: spacing 30 s, then 60 s, then 120 s.
        for _ in 0..3 {
            now += l.stats().interval;
            slow_down(&l, now);
        }
        assert_eq!(l.stats().interval, Duration::from_secs(240));
        // The probe that succeeds took its slot; the next one is 240 s later.
        let probe = l.reserve(now);
        now += probe.wait();
        drop(probe);
        assert_eq!(l.record(Adjust::Success, now), Transition::Desaturated);
        assert_eq!(l.reserve(now).wait(), Duration::from_secs(8));
        // A next slot already closer is kept.
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        while l.stats().mode != ThrottleMode::Saturated {
            slow_down(&l, t0);
        }
        let late = t0 + Duration::from_secs(1_000);
        assert_eq!(l.record(Adjust::Success, late), Transition::Desaturated);
        assert_eq!(l.reserve(late).wait(), Duration::ZERO);
    }

    /// Slots handed out while saturated are still held when a
    /// probe succeeds. The slots given after it fill the gaps between them,
    /// never closer than one interval to any of them.
    #[test]
    fn slots_after_desaturation_keep_clear_of_held_ones() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        while l.stats().mode != ThrottleMode::Saturated {
            slow_down(&l, t0);
        }
        // The probe and three requests held behind it, 30 s apart.
        let probe = l.reserve(t0);
        let now = t0 + probe.wait();
        let held: Vec<_> = (0..3).map(|_| hold(&l, now)).collect();
        let mut slots: Vec<Instant> = held.iter().map(|r| now + r.wait()).collect();
        // The probe succeeds 3 s into its slot: the next slot comes back
        // to 8 s, while the held slots stay where they are.
        let ok = now + Duration::from_secs(3);
        assert_eq!(l.record(Adjust::Success, ok), Transition::Desaturated);
        let interval = l.stats().interval;
        let new: Vec<_> = (0..12).map(|_| hold(&l, ok)).collect();
        assert_eq!(new.first().map(Reservation::wait), Some(interval));
        slots.extend(new.iter().map(|r| ok + r.wait()));
        slots.sort();
        for pair in slots.windows(2) {
            let gap = pair[1].saturating_duration_since(pair[0]);
            assert!(
                gap >= interval,
                "two slots {gap:?} apart (interval {interval:?})"
            );
        }
        // Cancelled held slots are free again; only the probe, sent, stays.
        drop(held);
        drop(new);
        assert_eq!(l.lock().pinned, vec![now]);
    }

    /// The exact slots after a desaturation: each new slot takes the first
    /// gap at least one interval away from the held slots, and a slot
    /// exactly one interval before a held one is not a conflict.
    #[test]
    fn slots_after_desaturation_fill_the_gaps() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        while l.stats().mode != ThrottleMode::Saturated {
            slow_down(&l, t0);
        }
        let probe = l.reserve(t0);
        let now = t0 + probe.wait();
        let _held: Vec<_> = (0..3).map(|_| hold(&l, now)).collect();
        let ok = now + Duration::from_secs(6);
        assert_eq!(l.record(Adjust::Success, ok), Transition::Desaturated);
        assert_eq!(l.stats().interval, Duration::from_secs(8));
        let new: Vec<_> = (0..8).map(|_| hold(&l, ok)).collect();
        let at: Vec<u64> = new
            .iter()
            .map(|r| (ok + r.wait()).saturating_duration_since(now).as_secs())
            .collect();
        // Held slots at 30, 60 and 90 s.
        assert_eq!(at, [14, 22, 38, 46, 68, 76, 98, 106]);
    }

    /// A reservation refused for being too late takes nothing.
    #[test]
    fn a_refused_reservation_takes_nothing() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let wall = SystemTime::now();
        drop(l.reserve(t0));
        for _ in 0..100 {
            assert!(l.reserve_within(t0, wall, ms(1_000)).slot().is_none());
            assert!(l.reserve_within(t0, wall, BASE).slot().is_none());
        }
        assert_eq!(l.stats().queued, 0);
        // Just long enough: the very next slot.
        let r = l.reserve_within(t0, wall, BASE + ms(1)).slot().unwrap();
        assert_eq!(r.wait(), BASE);
        // A free slot is never refused, even with no time left.
        let later = t0 + ms(10_000);
        assert_eq!(
            l.reserve_within(later, wall, Duration::ZERO)
                .slot()
                .unwrap()
                .wait(),
            Duration::ZERO
        );
    }

    /// Refused by the machine-wide slot: the local slot is given back.
    #[cfg(feature = "cross-process")]
    #[test]
    fn a_machine_refusal_gives_the_local_slot_back() {
        // No `{:?}` of an `Instant` here: on Windows it holds a `:`.
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("mb-limiter-refusal-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let wall = SystemTime::now();
        // Another process holds the machine slot 10 s ahead.
        let other = super::super::cross_process::slot_file(&dir, "h");
        for _ in 0..10 {
            other.reserve(Instant::now(), wall, Duration::from_secs(1), Duration::MAX);
        }
        let l = Limiter::new(LimiterConfig::default());
        l.coordinate(super::super::cross_process::slot_file(&dir, "h"));
        let t0 = Instant::now();
        assert!(l.reserve_within(t0, wall, ms(5_000)).slot().is_none());
        // The machine slot frees up: the local slot is still the first one.
        std::fs::remove_dir_all(&dir).unwrap();
        let r = l.reserve_within(t0, wall, Duration::MAX).slot().unwrap();
        assert_eq!(r.wait(), Duration::ZERO);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The first coordination file of a host wins; a later client asking
    /// for another directory shares it instead.
    #[cfg(feature = "cross-process")]
    #[test]
    fn the_first_coordination_file_wins() {
        let first = std::env::temp_dir().join("mb-limiter-first");
        let second = std::env::temp_dir().join("mb-limiter-second");
        let l = Limiter::new(LimiterConfig::default());
        let used = l
            .coordinate(super::super::cross_process::slot_file(&first, "h"))
            .to_path_buf();
        assert!(used.starts_with(&first));
        assert_eq!(
            l.coordinate(super::super::cross_process::slot_file(&second, "h")),
            used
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

    /// Reserves for a request that may be cancelled (dropped before sending).
    fn hold(l: &Arc<Limiter>, now: Instant) -> Reservation {
        l.reserve_within(now, SystemTime::now(), Duration::MAX)
            .slot()
            .unwrap_or_else(|| unreachable!("no slot is beyond Duration::MAX"))
    }

    /// A pause moves the queued slots later as a whole: same order, same
    /// spacing, and new slots after them.
    #[test]
    fn a_pause_moves_the_queue_without_reordering_it() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        drop(l.reserve(t0));
        let a = hold(&l, t0);
        let b = hold(&l, t0);
        assert_eq!((a.wait(), b.wait()), (BASE, BASE * 2));
        // Paused until 3.3 s, while `a` waits for 2 s and `b` for 4 s.
        l.record_scoped(
            Adjust::SlowDown { min_wait: None },
            t0 + ms(300),
            RateLimitScope::Global,
            None,
        );
        assert_eq!(a.remaining(t0 + BASE), ms(1300));
        assert_eq!(b.remaining(t0 + BASE * 2), ms(1300));
        assert_eq!(b.remaining(t0 + BASE * 2 + ms(1300)), Duration::ZERO);
        // A later caller comes after them, not inside the pause.
        let c = hold(&l, t0);
        assert_eq!(c.wait(), BASE * 3 + ms(1300));
        // The last moved slot, dropped, is given back.
        drop(c);
        drop(b);
        assert_eq!(hold(&l, t0).wait(), BASE * 2 + ms(1300));
        drop(a);
    }

    /// A reservation dropped before sending gives its slot back.
    #[test]
    fn a_cancelled_wait_gives_its_slot_back() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        drop(l.reserve(t0)); // sent at t0
        // Five requests cancelled one after the other while waiting.
        for i in 1..=5 {
            let at = t0 + ms(200 * i);
            let r = hold(&l, at);
            assert_eq!(r.wait(), BASE.saturating_sub(ms(200 * i)));
            drop(r);
        }
        // The next request only waits for the one actually sent.
        assert_eq!(l.reserve(t0 + ms(1_000)).wait(), ms(1000));
        assert_eq!(l.stats().queued, 0);
    }

    /// Given-back slots are reused once they end the queue, in any
    /// cancellation order; a slot followed by a held one stays taken.
    #[test]
    fn given_back_slots_are_reused_from_the_end_of_the_queue() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        drop(l.reserve(t0));
        let a = hold(&l, t0); // BASE
        let b = hold(&l, t0); // 2 BASE
        let c = hold(&l, t0); // 3 BASE
        drop(a);
        // `a` is followed by `b` and `c`: nothing to reuse yet.
        assert_eq!(l.reserve(t0).wait(), BASE * 4);
        let l = Limiter::new(LimiterConfig::default());
        drop(l.reserve(t0));
        let a = hold(&l, t0);
        let b2 = hold(&l, t0);
        let c2 = hold(&l, t0);
        drop(a);
        drop(c2);
        // `c2` ends the queue; `a` is still behind the held `b2`.
        assert_eq!(hold(&l, t0).wait(), BASE * 3);
        drop(b2);
        // Every waiting request is gone: the queue starts after the sent one.
        assert_eq!(l.reserve(t0).wait(), BASE);
        drop((b, c));
    }

    /// A slowdown during the wait keeps the slot taken.
    #[test]
    fn a_slot_shifted_by_a_slowdown_stays_taken() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        drop(l.reserve(t0));
        let r = hold(&l, t0);
        l.record(Adjust::SlowDown { min_wait: None }, t0);
        drop(r);
        assert_eq!(l.reserve(t0).wait(), BASE * 2);
    }

    /// A deferral pushes the next slot back, never forward, and is
    /// not a rate-limit response.
    #[test]
    fn a_deferral_pushes_the_next_slot_back() {
        let l = Limiter::new(LimiterConfig::default());
        let t0 = Instant::now();
        let wall = SystemTime::now();
        l.defer_until(t0, wall, wall + Duration::from_secs(90));
        assert_eq!(l.reserve(t0).wait(), Duration::from_secs(90));
        // The following slot is one interval after the deferred one.
        assert_eq!(l.reserve(t0).wait(), Duration::from_secs(90) + BASE);
        // An earlier or past moment does not bring the slots forward.
        l.defer_until(t0, wall, wall + Duration::from_secs(10));
        l.defer_until(t0, wall, wall - Duration::from_secs(10));
        assert_eq!(l.reserve(t0).wait(), Duration::from_secs(90) + BASE * 2);
        let stats = l.stats();
        assert_eq!(stats.interval, BASE);
        assert_eq!(stats.mode, ThrottleMode::Nominal);
        assert_eq!(stats.rate_limited_total, 0);
        // A far-off moment is capped at one hour.
        let far = Limiter::new(LimiterConfig::default());
        // 1,000 years: within the range of `SystemTime` on every platform
        // (Windows' is the narrowest), beyond what `Instant` may hold.
        let thousand_years = Duration::from_secs(1_000 * 365 * 86_400);
        far.defer_until(t0, wall, wall + thousand_years);
        assert_eq!(far.reserve(t0).wait(), MAX_DEFERRAL);
        let hour_and_a_bit = Limiter::new(LimiterConfig::default());
        hour_and_a_bit.defer_until(t0, wall, wall + MAX_DEFERRAL + Duration::from_secs(1));
        assert_eq!(hour_and_a_bit.reserve(t0).wait(), MAX_DEFERRAL);
    }

    /// The strictest settings of the live clients apply; when the
    /// strictest client is dropped, the interval goes back down.
    #[test]
    fn the_strictest_live_demand_applies() {
        let l = Limiter::new(LimiterConfig::default());
        let default = l.join(LimiterConfig::default());
        let slow = l.join(LimiterConfig {
            base_interval: Duration::from_secs(2),
            ..LimiterConfig::default()
        });
        let patient = l.join(LimiterConfig {
            recover_after: 1_000,
            recover_quiet: Duration::from_secs(1_000),
            ..LimiterConfig::default()
        });
        assert_eq!(l.stats().interval, Duration::from_secs(2));
        // The slowest recovery is kept: neither 10 successes nor 15 s suffice.
        let t0 = Instant::now();
        l.record(Adjust::SlowDown { min_wait: None }, t0);
        for i in 1..=16 {
            let at = t0 + Duration::from_secs(60 * i);
            assert_eq!(l.record(Adjust::Success, at), Transition::Unchanged);
        }
        assert_eq!(l.stats().interval, Duration::from_secs(4));
        // Dropping the patient client restores the default recovery; the
        // slowed interval is kept until then.
        drop(patient);
        assert_eq!(l.stats().interval, Duration::from_secs(4));
        let later = t0 + Duration::from_secs(2_000);
        assert!(matches!(
            l.record(Adjust::Success, later),
            Transition::Recovered { .. }
        ));
        assert_eq!(l.stats().interval, Duration::from_secs(2));
        assert_eq!(l.stats().mode, ThrottleMode::Nominal);
        // Dropping the slow client lowers the nominal interval.
        drop(slow);
        assert_eq!(l.stats().interval, BASE);
        assert_eq!(l.stats().mode, ThrottleMode::Nominal);
        // Without any client left, the last settings stay until the next one.
        drop(default);
        assert_eq!(l.stats().interval, BASE);
        let _next = l.join(LimiterConfig {
            base_interval: Duration::from_secs(3),
            ..LimiterConfig::default()
        });
        assert_eq!(l.stats().interval, Duration::from_secs(3));
    }

    /// A slowed interval stays within the bounds of the new settings.
    #[test]
    fn a_slowed_interval_follows_the_new_bounds() {
        let l = Limiter::new(LimiterConfig::default());
        let _default = l.join(LimiterConfig::default());
        let slow = l.join(LimiterConfig {
            base_interval: Duration::from_secs(10),
            max_interval: Duration::from_secs(10),
            ..LimiterConfig::default()
        });
        l.record(Adjust::SlowDown { min_wait: None }, Instant::now());
        assert_eq!(l.stats().interval, Duration::from_secs(10));
        assert_eq!(l.stats().mode, ThrottleMode::Nominal);
        drop(slow);
        // It was nominal at 10 s: it is nominal at 2 s now.
        assert_eq!(l.stats().interval, BASE);
        let slow = l.join(LimiterConfig {
            base_interval: Duration::from_secs(5),
            max_interval: Duration::from_secs(20),
            ..LimiterConfig::default()
        });
        l.record(Adjust::SlowDown { min_wait: None }, Instant::now());
        assert_eq!(l.stats().interval, Duration::from_secs(10));
        drop(slow);
        // Slowed at 10 s: clamped to the default cap of 8 s.
        assert_eq!(l.stats().interval, Duration::from_secs(8));
        assert_eq!(l.stats().mode, ThrottleMode::Slowed);
    }

    proptest::proptest! {
        /// Over any window W, sends ≤ ⌈W / interval⌉ + 1, whatever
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
            let bound = usize::try_from(window_ms.div_ceil(2000)).unwrap() + 1;
            for (i, start) in sends.iter().enumerate() {
                let in_window = sends[i..].iter().take_while(|t| **t - *start < w).count();
                proptest::prop_assert!(in_window <= bound, "{} > {}", in_window, bound);
            }
        }

        /// The rate holds when waiting requests are cancelled and
        /// give their slot back, with slowdowns in between.
        #[test]
        fn cancellations_never_exceed_the_rate(
            arrivals in proptest::collection::vec(0u64..10_000, 1..150),
            cancels in proptest::collection::vec(proptest::option::weighted(0.4, 0u64..1_000), 150),
            slowdowns in proptest::collection::vec(proptest::bool::weighted(0.1), 150),
            window_ms in 500u64..20_000,
        ) {
            let l = Limiter::new(LimiterConfig::default());
            let t0 = Instant::now();
            let mut arrivals = arrivals;
            arrivals.sort_unstable();
            // Waiting requests: (send time, cancel time, reservation).
            let mut pending: Vec<(Instant, Option<Instant>, Reservation)> = vec![];
            let mut sends = vec![];
            let settle = |pending: &mut Vec<(Instant, Option<Instant>, Reservation)>,
                              until: Instant,
                              sends: &mut Vec<Instant>,
                              i: usize| {
                loop {
                    // The earliest event among sends and cancellations.
                    let next = pending
                        .iter()
                        .enumerate()
                        .map(|(k, (at, cancel, _))| (cancel.map_or(*at, |c| c.min(*at)), k))
                        .min();
                    let Some((when, k)) = next else { break };
                    if when > until {
                        break;
                    }
                    let (at, cancel, r) = pending.swap_remove(k);
                    if cancel.is_some_and(|c| c < at) {
                        drop(r);
                    } else {
                        r.sent();
                        sends.push(at);
                        let adjust = if slowdowns[i % slowdowns.len()] {
                            Adjust::SlowDown { min_wait: None }
                        } else {
                            Adjust::Success
                        };
                        l.record(adjust, at);
                    }
                }
            };
            for (i, a) in arrivals.iter().enumerate() {
                let now = t0 + ms(*a);
                settle(&mut pending, now, &mut sends, i);
                let r = l
                    .reserve_within(now, SystemTime::now(), Duration::MAX)
                    .slot()
                    .unwrap_or_else(|| unreachable!("no slot is beyond Duration::MAX"));
                let at = now + r.wait();
                let cancel = cancels[i % cancels.len()].map(|d| now + ms(d));
                pending.push((at, cancel, r));
            }
            settle(&mut pending, t0 + Duration::from_secs(1_000_000), &mut sends, 0);
            sends.sort_unstable();
            let w = ms(window_ms);
            let bound = usize::try_from(window_ms.div_ceil(2000)).unwrap() + 1;
            for (i, start) in sends.iter().enumerate() {
                let in_window = sends[i..].iter().take_while(|t| **t - *start < w).count();
                proptest::prop_assert!(in_window <= bound, "{} > {}", in_window, bound);
            }
        }
    }
}
