//! `Call`: pure state machine driving one request through the limiter,
//! the retry policy, redirects and the MusicBrainz policy.
//!
//! Drivers (blocking or async) only execute the [`Step`]s it returns:
//! sleep, send, or return the result.

use std::hash::{BuildHasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use super::Shared;
use super::mb_policy::MbPolicy;
use super::retry::parse_retry_after;
use crate::auth::Auth;
use crate::config::{RateLimitInfo, RateLimitScope, SecretString, Timeouts};
use crate::error::{Error, RateLimitCause};
use crate::throttle::{Adjust, Outcome, Policy, Reservation, Reserved, ThrottleMode, Transition};
use crate::transport::{HttpRequest, Method, RawResponse, TransportError, TransportErrorKind};

const MAX_REDIRECTS: u32 = 5;

/// Current time, monotonic and wall-clock (for HTTP dates).
#[derive(Debug, Clone, Copy)]
pub(crate) struct Clock {
    pub(crate) mono: Instant,
    pub(crate) wall: SystemTime,
}

impl Clock {
    /// `mono` from the transport's clock; the wall clock is always the
    /// system's (HTTP dates and the cross-process file are real time).
    pub(crate) fn at(mono: Instant) -> Self {
        Self {
            mono,
            wall: SystemTime::now(),
        }
    }
}

/// What the driver reports to the call.
#[derive(Debug)]
pub(crate) enum Event {
    /// Start, or the requested wait is over.
    Ready,
    /// The transport returned a response.
    Response(RawResponse),
    /// The transport failed.
    TransportError(TransportError),
}

/// What the driver must do next.
#[derive(Debug)]
pub(crate) enum Step {
    Wait(Duration),
    Send(HttpRequest, Timeouts),
    Done(Result<RawResponse, Error>),
}

#[derive(Debug)]
enum State {
    /// Needs a slot from the limiter.
    Reserve,
    /// Holding a slot, sleeping until it comes.
    Waiting(Reservation),
    /// Request handed to the transport.
    InFlight,
    /// Token renewal handed to the transport (`oauth`).
    #[cfg(feature = "oauth")]
    Renewing(crate::auth::oauth::Lease),
    Finished,
}

/// Deadline used when `start + limit` overflows: about a hundred years.
const FAR_DEADLINE: Duration = Duration::from_secs(100 * 365 * 24 * 3600);

/// One request in progress.
#[derive(Debug)]
pub(crate) struct Call {
    shared: Arc<Shared>,
    request: HttpRequest,
    state: State,
    attempts: u32,
    redirects: u32,
    /// Limit named by the last `503` of this call, and the raw
    /// zone header it came from.
    scope: RateLimitScope,
    zone: Option<String>,
    deadline: Instant,
    rng: u64,
    #[cfg(feature = "tracing")]
    trace: (u64, Instant),
    /// The last response was a refusal and the request was not sent again yet.
    #[cfg(feature = "tracing")]
    refused: bool,
    /// Token source of an authenticated request; `None` for a public one.
    auth: Option<Auth>,
    /// Token of the attempt in flight, to tell the source which one a
    /// `401` rejected.
    sent_token: Option<SecretString>,
    /// The single retry after a `401` was used.
    auth_retried: bool,
}

impl Call {
    /// `limit` is the deadline of this call: the client's, or a shorter one
    /// set with `with_deadline`.
    pub(crate) fn new(
        shared: Arc<Shared>,
        request: HttpRequest,
        auth: Option<Auth>,
        start: Instant,
        limit: Duration,
    ) -> Self {
        // A deadline beyond the clock's range (`Duration::MAX` for "no
        // deadline") is far in the future, never already expired.
        let deadline = start
            .checked_add(limit)
            .or_else(|| start.checked_add(FAR_DEADLINE))
            .unwrap_or(start);
        let rng = RandomState::new().hash_one(start) | 1;
        Self {
            shared,
            request,
            state: State::Reserve,
            attempts: 0,
            redirects: 0,
            scope: RateLimitScope::Unknown,
            zone: None,
            deadline,
            rng,
            #[cfg(feature = "tracing")]
            trace: {
                use std::sync::atomic::{AtomicU64, Ordering};
                static NEXT: AtomicU64 = AtomicU64::new(1);
                (NEXT.fetch_add(1, Ordering::Relaxed), start)
            },
            #[cfg(feature = "tracing")]
            refused: false,
            auth,
            sent_token: None,
            auth_retried: false,
        }
    }

    #[cfg(any(test, fuzzing))]
    pub(crate) fn with_seed(mut self, seed: u64) -> Self {
        self.rng = seed | 1;
        self
    }

    pub(crate) fn advance(&mut self, event: Event, clock: Clock) -> Step {
        #[cfg(feature = "tracing")]
        let previous = match &event {
            Event::Ready => "wait",
            Event::Response(response) => {
                tracing::debug!(target: "musicbrainz_api::pipeline", call = self.trace.0,
                    status = response.status, "pipeline.response");
                "http"
            }
            Event::TransportError(_) => "transport_error",
        };
        let step = self.advance_inner(event, clock);
        #[cfg(feature = "tracing")]
        {
            let elapsed = clock.mono.saturating_duration_since(self.trace.1);
            self.trace.1 = clock.mono;
            let next = match &step {
                Step::Wait(_) if matches!(self.state, State::Waiting(_)) => "slot",
                Step::Wait(_) => "retry_or_contention",
                Step::Send(..) => "send",
                Step::Done(_) => "done",
            };
            tracing::debug!(target: "musicbrainz_api::pipeline", call = self.trace.0,
                previous, elapsed_ms = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX),
                next, "pipeline.step");
        }
        step
    }

    fn advance_inner(&mut self, event: Event, clock: Clock) -> Step {
        let state = std::mem::replace(&mut self.state, State::Finished);
        match (state, event) {
            (State::Reserve, Event::Ready) => self.reserve(clock),
            (State::Waiting(reservation), Event::Ready) => {
                let now = clock.mono;
                if now >= self.deadline || self.paused(now).is_some() {
                    // Release the obsolete slot before joining the queue again.
                    drop(reservation);
                    return self.reserve(clock);
                }
                // A slowdown or a deferral since the reservation moved the
                // whole queue later: wait for the moved slot, keeping the
                // place in the queue.
                let late = reservation.remaining(now);
                if !late.is_zero() {
                    if now.checked_add(late).is_none_or(|t| t >= self.deadline) {
                        drop(reservation);
                        let err = self.rate_limited(None, RateLimitCause::NoSlotBeforeDeadline);
                        return self.finish(Err(err));
                    }
                    self.state = State::Waiting(reservation);
                    return Step::Wait(late);
                }
                reservation.sent();
                self.send(clock.mono)
            }
            (State::InFlight, Event::Response(resp)) => self.on_response(resp, clock),
            (State::InFlight, Event::TransportError(err)) => self.on_transport_error(err, clock),
            #[cfg(feature = "oauth")]
            (State::Renewing(lease), Event::Response(resp)) => {
                let renewed = lease.complete(&resp, clock);
                drop(lease);
                match renewed {
                    Ok(()) => self.reserve(clock),
                    Err(e) => self.finish(Err(Error::Token(e))),
                }
            }
            #[cfg(feature = "oauth")]
            (State::Renewing(lease), Event::TransportError(err)) => {
                drop(lease);
                let e = crate::auth::oauth::RenewalFailed(err).into_token_error();
                self.finish(Err(Error::Token(e)))
            }
            (_, _) => {
                debug_assert!(false, "event received in an unexpected state");
                self.finish(Err(Error::Internal {
                    reason: "event received in an unexpected state",
                }))
            }
        }
    }

    fn finish(&mut self, result: Result<RawResponse, Error>) -> Step {
        self.state = State::Finished;
        Step::Done(result)
    }

    fn paused(&self, now: Instant) -> Option<(RateLimitScope, Duration)> {
        let search = self
            .request
            .url
            .split_once('?')
            .is_some_and(|(_, query)| query.split('&').any(|pair| pair.starts_with("query=")));
        self.shared.limiter.as_ref()?.paused(
            now,
            search,
            self.shared
                .settings
                .user_agent
                .as_ref()
                .map(crate::config::UserAgent::as_str),
        )
    }

    fn reserve(&mut self, clock: Clock) -> Step {
        let now = clock.mono;
        if now >= self.deadline {
            let err = self.rate_limited(None, RateLimitCause::NoSlotBeforeDeadline);
            return self.finish(Err(err));
        }
        #[cfg(feature = "oauth")]
        if let Some(step) = self.renew_if_due(clock) {
            return step;
        }
        let Some(limiter) = &self.shared.limiter else {
            return self.send(now);
        };
        let remaining = self.deadline.saturating_duration_since(now);
        if let Some((scope, wait)) = self.paused(now) {
            if scope == RateLimitScope::UserAgent || wait >= remaining {
                self.scope = scope;
                let err = self.rate_limited(Some(wait), RateLimitCause::NoSlotBeforeDeadline);
                return self.finish(Err(err));
            }
            self.state = State::Reserve;
            return Step::Wait(wait);
        }
        let reservation = match limiter.reserve_within(now, clock.wall, remaining) {
            Reserved::Slot(reservation) => reservation,
            Reserved::TooLate => {
                // The slot would come after the deadline: fail now, clearly,
                // without taking it.
                let err = self.rate_limited(None, RateLimitCause::NoSlotBeforeDeadline);
                return self.finish(Err(err));
            }
            // Another process is taking the machine-wide slot: ask again
            // shortly, sleeping like for any wait (never blocking a runtime).
            #[cfg(feature = "cross-process")]
            Reserved::Busy(pause) => {
                self.state = State::Reserve;
                return Step::Wait(pause);
            }
        };
        let wait = reservation.wait();
        if wait.is_zero() {
            reservation.sent();
            return self.send(now);
        }
        self.state = State::Waiting(reservation);
        Step::Wait(wait)
    }

    fn send(&mut self, now: Instant) -> Step {
        let mut request = self.request.clone();
        if let Some(auth) = &self.auth {
            // Asked at each attempt: a source may have a newer token.
            match auth.source.token() {
                Ok(token) => {
                    request
                        .headers
                        .push(("authorization", format!("Bearer {}", token.expose())));
                    self.sent_token = Some(token);
                }
                Err(e) => return self.finish(Err(Error::Token(e))),
            }
        }
        #[cfg(feature = "tracing")]
        if std::mem::take(&mut self.refused) {
            if let Some(limiter) = &self.shared.limiter {
                limiter.tally_retry();
            }
        }
        self.attempts = self.attempts.saturating_add(1);
        self.state = State::InFlight;
        let settings = &self.shared.settings;
        let remaining = self.deadline.saturating_duration_since(now);
        let timeouts = settings
            .timeouts
            .with_total(settings.timeouts.total().min(remaining));
        Step::Send(request, timeouts)
    }

    /// Renews the token first when it is about to expire or was rejected.
    /// The renewal goes to the token endpoint, outside the web
    /// service's rate limit, and is not one of the retry policy's attempts.
    #[cfg(feature = "oauth")]
    fn renew_if_due(&mut self, clock: Clock) -> Option<Step> {
        use crate::auth::TokenError;
        use crate::auth::oauth::Acquire;
        let renewal = self.auth.as_ref()?.renewal.clone()?;
        let now = clock.mono;
        match renewal.acquire(&self.shared.settings, clock) {
            Acquire::Ready => None,
            Acquire::Failed(e) => Some(self.finish(Err(Error::Token(e)))),
            Acquire::Wait(d) => {
                if now.checked_add(d).is_none_or(|t| t >= self.deadline) {
                    let e = TokenError::msg("the token was still being renewed at the deadline");
                    return Some(self.finish(Err(Error::Token(e))));
                }
                self.state = State::Reserve;
                Some(Step::Wait(d))
            }
            Acquire::Renew(request, lease) => {
                self.state = State::Renewing(lease);
                // The full timeout, not the time left before the deadline:
                // a renewal cut short may have rotated the refresh token on
                // the server without the client learning the new one. The
                // call still fails afterwards if its deadline has passed,
                // but the renewed tokens are kept.
                Some(Step::Send(request, self.shared.settings.timeouts))
            }
        }
    }

    /// A `401` on an authenticated request: retried once, through the
    /// limiter, when the source has another token. The server
    /// rejects before processing, so this holds for writes too.
    fn retry_unauthorized(&mut self, clock: Clock) -> Option<Step> {
        if self.auth_retried {
            return None;
        }
        let auth = self.auth.as_ref()?;
        let token = self.sent_token.take()?;
        if !auth.source.rejected(&token) {
            return None;
        }
        self.auth_retried = true;
        // Not one of the retry policy's attempts.
        self.attempts = self.attempts.saturating_sub(1);
        self.state = State::Reserve;
        Some(self.reserve(clock))
    }

    fn on_response(&mut self, resp: RawResponse, clock: Clock) -> Step {
        let retry_after = resp
            .headers
            .get("retry-after")
            .and_then(|v| parse_retry_after(v, clock.wall));
        if matches!(resp.status, 301 | 302 | 303 | 307 | 308) {
            return self.on_redirect(resp, clock);
        }
        if resp.status == 401 {
            self.report(
                Outcome {
                    status: resp.status,
                    retry_after: None,
                },
                None,
                clock.mono,
            );
            if let Some(step) = self.retry_unauthorized(clock) {
                return step;
            }
            return self.finish(Ok(resp));
        }
        let retry = self.shared.settings.retry;

        // A rate-limit refusal: MusicBrainz sends 503; a mirror or a proxy
        // in front of it may send 429 (RFC 6585). Both mean the request was
        // not processed, and both are handled alike.
        let refused = matches!(resp.status, 429 | 503);
        if refused {
            self.scope = RateLimitScope::from_headers(&resp.headers);
            self.zone = RateLimitScope::raw_zone(&resp.headers).map(str::to_owned);
            #[cfg(feature = "tracing")]
            {
                self.refused = true;
                tracing::debug!(
                    target: "musicbrainz_api::throttle",
                    scope = ?self.scope,
                    zone = self.zone.as_deref().unwrap_or(""),
                    "throttle.refused"
                );
            }
        }
        self.report(
            Outcome {
                status: resp.status,
                // The retry budget limits this call. A longer global pause
                // still applies to other calls sharing the host.
                retry_after: if refused && self.scope == RateLimitScope::Global {
                    retry_after
                } else {
                    retry_after.map(|d| d.min(retry.max_retry_after))
                },
            },
            retry_after,
            clock.mono,
        );

        let retryable_status = refused || matches!(resp.status, 502 | 504);
        // Writes are only retried on a rate-limit refusal (refused
        // before processing).
        let allowed = self.request.method.is_idempotent() || refused;
        // With a limiter, a rate-limit refusal gives its
        // attempt back. The limiter already spaces the retries, so only the
        // deadline bounds them. Without a limiter, refusals use up attempts.
        if refused && self.shared.limiter.is_some() {
            self.attempts = self.attempts.saturating_sub(1);
        }
        let attempts_left = self.attempts < retry.max_attempts;
        // A final refusal becomes a RateLimited error carrying the saturation state.
        let give_up = |call: &Self, resp: RawResponse| {
            if refused {
                Err(call.rate_limited(retry_after, RateLimitCause::Refused))
            } else {
                Ok(resp)
            }
        };
        if (refused && self.scope == RateLimitScope::UserAgent)
            || !(retryable_status && allowed && attempts_left)
        {
            let result = give_up(self, resp);
            return self.finish(result);
        }
        if let Some(ra) = retry_after {
            if ra > retry.max_retry_after {
                let err = self.rate_limited(Some(ra), RateLimitCause::Refused);
                return self.finish(Err(err));
            }
        }
        let backoff = retry_after.unwrap_or_else(|| self.jitter());
        let fallback = give_up(self, resp);
        self.backoff_or(backoff, clock, fallback)
    }

    fn on_transport_error(&mut self, err: TransportError, clock: Clock) -> Step {
        let retry = self.shared.settings.retry;
        // A failed connection was never sent; a timeout might have been processed.
        let allowed =
            self.request.method.is_idempotent() || err.kind() == TransportErrorKind::Connect;
        if !(err.is_transient() && allowed && self.attempts < retry.max_attempts) {
            return self.finish(Err(err.into()));
        }
        let backoff = self.jitter();
        self.backoff_or(backoff, clock, Err(err.into()))
    }

    /// Waits `backoff` then reserves a new slot, unless the deadline would be
    /// exceeded, in which case `fallback` is returned.
    fn backoff_or(
        &mut self,
        backoff: Duration,
        clock: Clock,
        fallback: Result<RawResponse, Error>,
    ) -> Step {
        let now = clock.mono;
        if now.checked_add(backoff).is_none_or(|t| t >= self.deadline) {
            return self.finish(fallback);
        }
        self.state = State::Reserve;
        if backoff.is_zero() {
            return self.reserve(clock);
        }
        Step::Wait(backoff)
    }

    fn on_redirect(&mut self, resp: RawResponse, clock: Clock) -> Step {
        let now = clock.mono;
        self.report(
            Outcome {
                status: resp.status,
                retry_after: None,
            },
            None,
            now,
        );
        let Some(location) = resp.headers.get("location") else {
            return self.finish(Ok(resp));
        };
        self.redirects = self.redirects.saturating_add(1);
        if self.redirects > MAX_REDIRECTS {
            return self.finish(Err(Error::Redirect {
                reason: format!("more than {MAX_REDIRECTS} redirects"),
            }));
        }
        let Some(target) = resolve(&self.request.url, location) else {
            return self.finish(Err(Error::Redirect {
                reason: "unsupported Location header".to_owned(),
            }));
        };
        let was_https = self.request.url.starts_with("https://");
        if was_https && !target.starts_with("https://") {
            return self.finish(Err(Error::Redirect {
                reason: "refusing to leave HTTPS".to_owned(),
            }));
        }
        // Only within the origin, or up from HTTP to HTTPS on the same
        // host: the body, the User-Agent (contact) and the credentials
        // never go to another server.
        let upgrade = !was_https
            && target.starts_with("https://")
            && authority(&target) == authority(&self.request.url);
        if origin(&target) != origin(&self.request.url) && !upgrade {
            return self.finish(Err(Error::Redirect {
                reason: format!("refusing to leave {}", origin(&self.request.url)),
            }));
        }
        if resp.status == 303 {
            self.request.method = Method::Get;
            self.request.body = None;
            self.request.headers.retain(|(n, _)| *n != "content-type");
        }
        self.request.url = target;
        self.state = State::Reserve;
        self.reserve(clock)
    }

    fn is_saturated(&self) -> bool {
        self.shared
            .limiter
            .as_ref()
            .is_some_and(|l| l.stats().mode == ThrottleMode::Saturated)
    }

    fn rate_limited(&self, retry_after: Option<Duration>, cause: RateLimitCause) -> Error {
        Error::RateLimited {
            retry_after,
            saturated: self.is_saturated(),
            scope: self.scope,
            cause,
        }
    }

    /// Reports an outcome to the limiter and to the observers.
    fn report(&self, outcome: Outcome, raw_retry_after: Option<Duration>, now: Instant) {
        let Some(limiter) = &self.shared.limiter else {
            return;
        };
        let adjust = MbPolicy.on_outcome(outcome);
        let transition = if matches!(adjust, Adjust::SlowDown { .. }) {
            limiter.record_scoped(
                adjust,
                now,
                self.scope,
                self.shared
                    .settings
                    .user_agent
                    .as_ref()
                    .map(crate::config::UserAgent::as_str),
            )
        } else {
            limiter.record(adjust, now)
        };
        #[cfg(feature = "tracing")]
        self.trace_transition(transition, raw_retry_after);
        if let Adjust::SlowDown { .. } = adjust {
            let stats = limiter.stats();
            let new_interval = stats.interval;
            let saturated = stats.mode == ThrottleMode::Saturated;
            if let Some(cb) = &self.shared.settings.on_rate_limited {
                cb(&RateLimitInfo {
                    host: self.shared.settings.base_url.host().to_owned(),
                    retry_after: raw_retry_after,
                    new_interval,
                    saturated,
                    scope: self.scope,
                    zone: self.zone.clone(),
                });
            }
        }
        #[cfg(feature = "tracing")]
        {
            let refused = matches!(adjust, Adjust::SlowDown { .. });
            if let Some(summary) = limiter.tally_response(refused, now) {
                tracing::info!(
                    target: "musicbrainz_api::throttle",
                    refused = summary.refused,
                    retried = summary.retried,
                    window_s = summary.window.as_secs(),
                    "throttle.summary"
                );
            }
        }
        #[cfg(not(feature = "tracing"))]
        let _: Transition = transition;
    }

    /// One event per change of the limiter; exactly one warning per refusal.
    #[cfg(feature = "tracing")]
    fn trace_transition(&self, transition: Transition, retry_after: Option<Duration>) {
        let zone = self.zone.as_deref().unwrap_or("");
        // Left out of the event when the server sent no `Retry-After`.
        let retry_after_ms = retry_after.map(millis);
        match transition {
            Transition::SlowedDown {
                previous_interval,
                new_interval,
            } => tracing::warn!(
                target: "musicbrainz_api::throttle",
                scope = ?self.scope,
                zone,
                retry_after_ms,
                previous_interval_ms = millis(previous_interval),
                interval_ms = millis(new_interval),
                "throttle.slowdown"
            ),
            Transition::Paused { pause } => tracing::warn!(
                target: "musicbrainz_api::throttle",
                scope = ?self.scope,
                zone,
                retry_after_ms,
                pause_ms = millis(pause),
                "throttle.paused"
            ),
            Transition::Recovered { new_interval } => tracing::info!(
                target: "musicbrainz_api::throttle",
                interval_ms = millis(new_interval),
                "throttle.recovered"
            ),
            Transition::Saturated { probe_interval } => tracing::warn!(
                target: "musicbrainz_api::throttle",
                scope = ?self.scope,
                zone,
                retry_after_ms,
                probe_interval_s = probe_interval.as_secs(),
                "throttle.saturated: the server keeps refusing requests at the slowest rate; \
                 likely other clients on the same IP address, or server overload"
            ),
            Transition::Desaturated => tracing::info!(
                target: "musicbrainz_api::throttle",
                "throttle.desaturated"
            ),
            Transition::Unchanged => {}
        }
    }

    /// Full jitter: uniform in `[0, ceiling(attempt)]` (xorshift64).
    fn jitter(&mut self) -> Duration {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        let ceiling = self.shared.settings.retry.backoff_ceiling(self.attempts);
        let ceiling_ms = u64::try_from(ceiling.as_millis()).unwrap_or(u64::MAX);
        Duration::from_millis(
            self.rng
                .checked_rem(ceiling_ms.saturating_add(1))
                .unwrap_or(0),
        )
    }
}

/// Whole milliseconds, for event fields.
#[cfg(feature = "tracing")]
fn millis(d: Duration) -> u64 {
    u64::try_from(d.as_millis()).unwrap_or(u64::MAX)
}

/// `scheme://authority` of an absolute URL.
fn origin(url: &str) -> &str {
    let after_scheme = url.find("://").map_or(0, |i| i.saturating_add(3));
    let end = url
        .get(after_scheme..)
        .and_then(|rest| rest.find(['/', '?', '#']))
        .map_or(url.len(), |i| i.saturating_add(after_scheme));
    url.get(..end).unwrap_or(url)
}

/// `authority` (host and port) of an absolute URL.
fn authority(url: &str) -> &str {
    let o = origin(url);
    o.find("://")
        .and_then(|i| o.get(i.saturating_add(3)..))
        .unwrap_or(o)
}

/// Resolves a `Location` header: absolute URL or absolute path.
fn resolve(current: &str, location: &str) -> Option<String> {
    let location = location.trim();
    if location.starts_with("https://") || location.starts_with("http://") {
        Some(location.to_owned())
    } else if location.starts_with('/') && !location.starts_with("//") {
        Some(format!("{}{location}", origin(current)))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use std::collections::VecDeque;
    use std::sync::Mutex;

    use super::*;
    use crate::auth::{TokenError, TokenSource};
    use crate::config::{Contact, Settings, Throttle, UserAgent};
    use crate::pipeline::RetryPolicy;
    use crate::transport::Headers;

    enum Scripted {
        Resp(u16, &'static [(&'static str, &'static str)]),
        #[cfg_attr(not(feature = "oauth"), allow(dead_code, reason = "oauth tests"))]
        Json(u16, &'static str),
        Fail(TransportErrorKind),
    }

    struct Run {
        result: Result<RawResponse, Error>,
        sent: Vec<(Instant, HttpRequest)>,
        elapsed: Duration,
    }

    fn settings() -> Settings {
        Settings {
            user_agent: Some(UserAgent::new("Test", "1", Contact::email("t@example.org")).unwrap()),
            throttle: Throttle::isolated(),
            ..Settings::default()
        }
    }

    /// Drives a call against a scripted transport with a simulated clock.
    fn run(settings: Settings, method: Method, script: Vec<Scripted>) -> Run {
        run_shared(
            &Arc::new(Shared::new(settings)),
            method,
            script,
            Instant::now(),
        )
    }

    fn run_shared(
        shared: &Arc<Shared>,
        method: Method,
        script: Vec<Scripted>,
        start: Instant,
    ) -> Run {
        let auth = Auth::fixed(SecretString::new("t"));
        run_auth(shared, method, script, start, Some(auth))
    }

    fn run_auth(
        shared: &Arc<Shared>,
        method: Method,
        script: Vec<Scripted>,
        start: Instant,
        auth: Option<Auth>,
    ) -> Run {
        let mut script: VecDeque<_> = script.into();
        let request = HttpRequest {
            method,
            url: "https://musicbrainz.org/ws/2/artist/x?fmt=json".to_owned(),
            headers: vec![],
            body: None,
        };
        let limit = shared.settings.deadline;
        let mut call = Call::new(Arc::clone(shared), request, auth, start, limit).with_seed(42);
        let mut now = start;
        let wall = SystemTime::UNIX_EPOCH;
        let mut sent = vec![];
        let mut event = Event::Ready;
        loop {
            match call.advance(event, Clock { mono: now, wall }) {
                Step::Wait(d) => {
                    now += d;
                    event = Event::Ready;
                }
                Step::Send(req, _) => {
                    sent.push((now, req));
                    event = match script.pop_front().expect("script exhausted") {
                        Scripted::Resp(status, headers) => Event::Response(RawResponse::new(
                            status,
                            headers.iter().copied().collect(),
                            Vec::new(),
                        )),
                        Scripted::Json(status, body) => {
                            Event::Response(RawResponse::new(status, Headers::new(), body.into()))
                        }
                        Scripted::Fail(kind) => {
                            Event::TransportError(TransportError::new(kind, None))
                        }
                    };
                }
                Step::Done(result) => {
                    return Run {
                        result,
                        sent,
                        elapsed: now - start,
                    };
                }
            }
        }
    }

    use Scripted::{Fail, Resp};

    #[test]
    fn success_first_try() {
        let r = run(settings(), Method::Get, vec![Resp(200, &[])]);
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent.len(), 1);
    }

    #[test]
    fn retries_503_with_retry_after_through_the_limiter() {
        let r = run(
            settings(),
            Method::Get,
            vec![Resp(503, &[("Retry-After", "2")]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent.len(), 2);
        // Retry-After 2 s, but the slowed limiter imposes 4 s.
        let gap = r.sent[1].0 - r.sent[0].0;
        assert!(gap >= Duration::from_secs(4), "{gap:?}");
    }

    #[test]
    fn retry_after_beyond_cap_fails_without_sleeping() {
        // Even when the deadline would leave time to wait.
        let s = Settings {
            deadline: Duration::from_secs(7200),
            ..settings()
        };
        let r = run(s, Method::Get, vec![Resp(503, &[("retry-after", "3600")])]);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited { retry_after: Some(d), saturated: false, cause: RateLimitCause::Refused, .. }) if d == Duration::from_secs(3600)
        ));
        assert!(r.elapsed < Duration::from_secs(1));
        // At the cap itself, the wait is accepted.
        let r = run(
            settings(),
            Method::Get,
            vec![Resp(503, &[("retry-after", "60")]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert!(r.elapsed >= Duration::from_secs(60), "{:?}", r.elapsed);
    }

    #[test]
    fn retries_timeouts_then_succeeds() {
        let r = run(
            settings(),
            Method::Get,
            vec![Fail(TransportErrorKind::Timeout), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        // Three timeouts use up the three attempts.
        let r = run(
            settings(),
            Method::Get,
            (0..3).map(|_| Fail(TransportErrorKind::Timeout)).collect(),
        );
        assert!(
            matches!(r.result, Err(Error::Transport(_))),
            "{:?}",
            r.result
        );
        assert_eq!(r.sent.len(), 3);
    }

    #[test]
    fn exhausted_attempts_return_the_last_response() {
        let r = run(
            settings(),
            Method::Get,
            vec![Resp(502, &[]), Resp(504, &[]), Resp(502, &[])],
        );
        assert_eq!(r.result.unwrap().status, 502);
        assert_eq!(r.sent.len(), 3);
        // Without a limiter, refusals use up attempts too.
        let s = Settings {
            throttle: Throttle::disabled(),
            rate_limit_opt_in: true,
            ..settings()
        };
        let r = run(
            s,
            Method::Get,
            vec![Resp(503, &[]), Resp(503, &[]), Resp(503, &[])],
        );
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                saturated: false,
                cause: RateLimitCause::Refused,
                ..
            })
        ));
        assert_eq!(r.sent.len(), 3);
    }

    /// With a limiter, refusals give their attempt back;
    /// only the deadline bounds them. Other failures still count.
    #[test]
    fn refusals_do_not_use_up_attempts() {
        let script = vec![
            Resp(503, &[("retry-after", "1")]),
            Resp(502, &[]),
            Resp(503, &[("retry-after", "1")]),
            Resp(503, &[("retry-after", "1")]),
            Resp(503, &[("retry-after", "1")]),
            Resp(502, &[]),
            Resp(503, &[("retry-after", "1")]),
            Resp(200, &[]),
        ];
        let r = run(settings(), Method::Get, script);
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent.len(), 8);
        // The third 502 is the third counted attempt: given up.
        let script = vec![
            Resp(502, &[]),
            Resp(503, &[("retry-after", "1")]),
            Resp(502, &[]),
            Resp(502, &[]),
            Resp(200, &[]),
        ];
        let r = run(settings(), Method::Get, script);
        assert_eq!(r.result.unwrap().status, 502);
        assert_eq!(r.sent.len(), 4);
    }

    #[test]
    fn post_is_only_retried_on_a_refusal() {
        let r = run(settings(), Method::Post, vec![Resp(502, &[])]);
        assert_eq!(r.result.unwrap().status, 502);
        let r = run(
            settings(),
            Method::Post,
            vec![Fail(TransportErrorKind::Timeout)],
        );
        assert!(matches!(r.result, Err(Error::Transport(_))));
        let r = run(
            settings(),
            Method::Post,
            vec![Resp(503, &[]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        // A 429 is a refusal too.
        let r = run(
            settings(),
            Method::Post,
            vec![Resp(429, &[]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
    }

    /// A 429 (mirror, proxy) is handled like a 503: the limiter
    /// slows down, the attempt is given back, and a final one becomes
    /// `RateLimited`.
    #[test]
    fn a_429_is_a_rate_limit_refusal() {
        let r = run(
            settings(),
            Method::Get,
            vec![Resp(429, &[("retry-after", "1")]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent.len(), 2);
        let s = Settings {
            throttle: Throttle::disabled(),
            rate_limit_opt_in: true,
            ..settings()
        };
        let r = run(
            s,
            Method::Get,
            vec![Resp(429, &[]), Resp(429, &[]), Resp(429, &[])],
        );
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                cause: RateLimitCause::Refused,
                ..
            })
        ));
        assert_eq!(r.sent.len(), 3);
    }

    #[test]
    fn non_transient_errors_are_not_retried() {
        let r = run(settings(), Method::Get, vec![Fail(TransportErrorKind::Tls)]);
        assert!(matches!(r.result, Err(Error::Transport(_))));
        let r = run(
            settings(),
            Method::Get,
            vec![Fail(TransportErrorKind::BodyTooLarge { limit: 10 })],
        );
        assert!(matches!(r.result, Err(Error::BodyTooLarge { limit: 10 })));
    }

    #[test]
    fn deadline_bounds_the_whole_call() {
        let s = Settings {
            deadline: Duration::from_secs(3),
            retry: RetryPolicy::default().with_max_attempts(10),
            ..settings()
        };
        let script = (0..10)
            .map(|_| Resp(503, &[("retry-after", "2")]))
            .collect();
        let r = run(s, Method::Get, script);
        assert!(r.elapsed < Duration::from_secs(3), "{:?}", r.elapsed);
        assert!(matches!(r.result, Err(Error::RateLimited { .. })));
    }

    #[test]
    fn an_unbounded_deadline_does_not_expire() {
        let s = Settings {
            deadline: Duration::MAX,
            ..settings()
        };
        let r = run(s, Method::Get, vec![Scripted::Json(200, "{}")]);
        assert_eq!(r.sent.len(), 1);
        assert!(r.result.is_ok(), "{:?}", r.result.err());
        // The far deadline is about a hundred years away.
        let request = HttpRequest {
            method: Method::Get,
            url: "https://musicbrainz.org/ws/2/artist/x?fmt=json".to_owned(),
            headers: vec![],
            body: None,
        };
        let start = Instant::now();
        let call = Call::new(
            Arc::new(Shared::new(settings())),
            request,
            None,
            start,
            Duration::MAX,
        );
        assert_eq!(
            call.deadline.duration_since(start),
            Duration::from_secs(3_153_600_000)
        );
    }

    #[test]
    #[allow(clippy::panic, reason = "unexpected steps in a test")]
    fn queued_call_rechecks_a_later_refusal_and_its_deadline() {
        for limit in [3, 10] {
            let shared = Arc::new(Shared::new(settings()));
            let start = Instant::now();
            let limiter = shared.limiter.as_ref().unwrap();
            limiter.reserve(start).sent();
            let mut call = Call::new(
                Arc::clone(&shared),
                HttpRequest::new(Method::Get, "https://example.org/"),
                None,
                start,
                Duration::from_secs(limit),
            );
            let Step::Wait(wait) = call.advance(Event::Ready, Clock::at(start)) else {
                panic!("expected a queued slot");
            };
            let refused = start + Duration::from_millis(100);
            limiter.record(
                Adjust::SlowDown {
                    min_wait: Some(Duration::from_secs(5)),
                },
                refused,
            );
            let wake = start + wait;
            let step = call.advance(Event::Ready, Clock::at(wake));
            if limit == 3 {
                assert!(matches!(
                    step,
                    Step::Done(Err(Error::RateLimited {
                        cause: RateLimitCause::NoSlotBeforeDeadline,
                        ..
                    }))
                ));
            } else {
                let Step::Wait(extra) = step else {
                    panic!("expected a new slot");
                };
                assert_eq!(wake + extra, refused + Duration::from_secs(5));
                assert!(matches!(
                    call.advance(Event::Ready, Clock::at(wake + extra)),
                    Step::Send(..)
                ));
            }
            assert_eq!(limiter.stats().queued, 0);
        }
    }

    /// Puts the shared limiter in saturation.
    fn saturate(shared: &Shared, now: Instant) {
        let limiter = shared.limiter.as_ref().unwrap();
        for _ in 0..6 {
            limiter.record(Adjust::SlowDown { min_wait: None }, now);
        }
        assert_eq!(limiter.stats().mode, ThrottleMode::Saturated);
    }

    /// Requests failing at once on their deadline do not take the probe
    /// slot: once it is due, the next request is sent. (Live session of
    /// 2026-12-02: millions of refused reservations had pushed the slot a
    /// year ahead, and the process never sent a request again.)
    #[test]
    fn deadline_failures_do_not_push_the_next_slot_back() {
        let s = Settings {
            deadline: Duration::from_secs(10),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        saturate(&shared, t0);
        for i in 0..10_000 {
            let r = run_shared(&shared, Method::Get, vec![], t0 + Duration::from_millis(i));
            assert!(matches!(
                r.result,
                Err(Error::RateLimited {
                    saturated: true,
                    ..
                })
            ));
            assert!(r.sent.is_empty());
        }
        // The probe slot (30 s after saturation) is still there.
        let r = run_shared(
            &shared,
            Method::Get,
            vec![Resp(200, &[])],
            t0 + Duration::from_secs(25),
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent[0].0, t0 + Duration::from_secs(30));
    }

    /// During a saturation burst, a request waits for the probes
    /// (refusals do not use up its attempts) and succeeds before its deadline.
    #[test]
    fn a_request_survives_a_short_saturation_burst() {
        // Probes at +30 s, +60 s, +120 s, +240 s: a long deadline lets three
        // refusals happen (with the default 120 s, about 1.5 min of burst).
        let s = Settings {
            deadline: Duration::from_secs(600),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        saturate(&shared, t0);
        let script = vec![
            Resp(503, &[("retry-after", "1")]),
            Resp(503, &[("retry-after", "1")]),
            Resp(503, &[("retry-after", "1")]),
            Resp(200, &[]),
        ];
        let r = run_shared(&shared, Method::Get, script, t0);
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(
            r.sent.len(),
            4,
            "more attempts than max_attempts while saturated"
        );
        // Probes are spaced 30 s, then 60 s, then 120 s: nothing in between.
        let gaps: Vec<_> = r
            .sent
            .windows(2)
            .map(|w| (w[1].0 - w[0].0).as_secs())
            .collect();
        assert!(gaps.iter().all(|g| *g >= 30), "{gaps:?}");
        assert!(r.elapsed < Duration::from_secs(600));
        let mode = shared.limiter.as_ref().unwrap().stats().mode;
        assert_eq!(mode, ThrottleMode::Slowed);
    }

    /// When the deadline cannot be met, the request fails at once
    /// and says that the saturation is external.
    #[test]
    fn a_saturated_deadline_fails_immediately_with_the_flag() {
        let s = Settings {
            deadline: Duration::from_secs(20),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        saturate(&shared, t0);
        let r = run_shared(&shared, Method::Get, vec![], t0);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                saturated: true,
                cause: RateLimitCause::NoSlotBeforeDeadline,
                ..
            })
        ));
        assert!(r.sent.is_empty());
        assert_eq!(r.elapsed, Duration::ZERO);
        let msg = r.result.unwrap_err().to_string();
        assert!(msg.contains("other clients on the same IP"), "{msg}");
    }

    /// Another process holding the slot file lock makes the call wait a
    /// few milliseconds and ask again: the thread is never blocked.
    #[cfg(feature = "cross-process")]
    #[test]
    fn a_busy_slot_file_is_a_short_wait() {
        let nanos = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("mb-call-busy-{}-{nanos}", std::process::id()));
        let s = Settings {
            coordination: crate::config::Coordination::Dir(dir.clone()),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        // A first call creates the slot file.
        let r = run_shared(&shared, Method::Get, vec![Scripted::Resp(200, &[])], t0);
        assert!(r.result.is_ok());
        let path = std::fs::read_dir(&dir)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let holder = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();
        fs4::FileExt::lock(&holder).unwrap();
        let request = HttpRequest::new(Method::Get, "https://musicbrainz.org/ws/2/artist/x");
        let mut call = Call::new(
            Arc::clone(&shared),
            request,
            None,
            t0,
            Duration::from_secs(60),
        );
        let wall = SystemTime::UNIX_EPOCH;
        let step = call.advance(Event::Ready, Clock { mono: t0, wall });
        assert!(
            matches!(step, Step::Wait(d) if d == crate::throttle::LOCK_RETRY),
            "{step:?}"
        );
        fs4::FileExt::unlock(&holder).unwrap();
        // Free again: the next slot, 2 s after the first call.
        let later = t0 + crate::throttle::LOCK_RETRY;
        let wall = wall + crate::throttle::LOCK_RETRY;
        let step = call.advance(Event::Ready, Clock { mono: later, wall });
        assert!(
            matches!(step, Step::Wait(d) if d == Duration::from_secs(2).saturating_sub(crate::throttle::LOCK_RETRY)),
            "{step:?}"
        );
        drop(call);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_slot_after_the_deadline_fails_immediately() {
        let s = Settings {
            deadline: Duration::from_millis(500),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        // Occupies the first slot: the next one is 2 s later.
        drop(shared.limiter.as_ref().unwrap().reserve(t0));
        let r = run_shared(&shared, Method::Get, vec![], t0);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                retry_after: None,
                saturated: false,
                cause: RateLimitCause::NoSlotBeforeDeadline,
                ..
            })
        ));
        assert!(r.sent.is_empty());
        // No 503 was received, so the message does not blame the server.
        let msg = r.result.unwrap_err().to_string();
        assert_eq!(
            msg,
            "rate limited: the next request slot comes after the deadline"
        );
    }

    /// From plain HTTP, a redirect may only move up to HTTPS on the same
    /// host and port.
    #[test]
    fn a_redirect_may_upgrade_to_https_on_the_same_host() {
        let follow = |location: &str| {
            let s = Settings {
                throttle: Throttle::disabled(),
                ..settings()
            };
            let request = HttpRequest::new(Method::Get, "http://localhost:5000/ws/2/x");
            let t0 = Instant::now();
            let mut call = Call::new(
                Arc::new(Shared::new(s)),
                request,
                None,
                t0,
                Duration::from_secs(60),
            );
            let clock = Clock {
                mono: t0,
                wall: SystemTime::UNIX_EPOCH,
            };
            assert!(matches!(call.advance(Event::Ready, clock), Step::Send(..)));
            let headers = [("location", location)].into_iter().collect();
            call.advance(
                Event::Response(RawResponse::new(301, headers, vec![])),
                clock,
            )
        };
        let step = follow("https://localhost:5000/ws/2/x");
        assert!(
            matches!(&step, Step::Send(req, _) if req.url == "https://localhost:5000/ws/2/x"),
            "{step:?}"
        );
        for location in [
            "https://elsewhere:5000/ws/2/x",
            "http://localhost:5001/ws/2/x",
        ] {
            let step = follow(location);
            assert!(
                matches!(step, Step::Done(Err(Error::Redirect { .. }))),
                "{location}: {step:?}"
            );
        }
    }

    /// A 303 turns a write into a GET without its body; 307 keeps both.
    #[test]
    fn a_303_drops_the_body_and_its_type() {
        let follow = |status: u16| {
            let mut request = HttpRequest::new(Method::Post, "https://musicbrainz.org/ws/2/x");
            request.headers = vec![
                ("content-type", "application/xml".to_owned()),
                ("accept", "application/json".to_owned()),
            ];
            request.body = Some(crate::transport::Body {
                content_type: "application/xml",
                bytes: b"<x/>".to_vec(),
            });
            let t0 = Instant::now();
            let mut call = Call::new(
                Arc::new(Shared::new(settings())),
                request,
                None,
                t0,
                Duration::from_secs(60),
            );
            let clock = Clock {
                mono: t0,
                wall: SystemTime::UNIX_EPOCH,
            };
            assert!(matches!(call.advance(Event::Ready, clock), Step::Send(..)));
            let headers = [("location", "/ws/2/y")].into_iter().collect();
            let mut step = call.advance(
                Event::Response(RawResponse::new(status, headers, vec![])),
                clock,
            );
            let mut now = t0;
            while let Step::Wait(d) = step {
                now += d;
                step = call.advance(
                    Event::Ready,
                    Clock {
                        mono: now,
                        wall: SystemTime::UNIX_EPOCH,
                    },
                );
            }
            assert!(
                matches!(step, Step::Send(..)),
                "expected a request: {step:?}"
            );
            let Step::Send(req, _) = step else {
                unreachable!("checked above")
            };
            req
        };
        let after_303 = follow(303);
        assert_eq!(after_303.method, Method::Get);
        assert!(after_303.body.is_none());
        assert_eq!(after_303.header("content-type"), None);
        assert_eq!(after_303.header("accept"), Some("application/json"));
        let after_307 = follow(307);
        assert_eq!(after_307.method, Method::Post);
        assert!(after_307.body.is_some());
        assert_eq!(after_307.header("content-type"), Some("application/xml"));
    }

    #[test]
    fn only_absolute_locations_are_followed() {
        let here = "https://musicbrainz.org/ws/2/x";
        assert_eq!(
            resolve(here, " /ws/2/y "),
            Some("https://musicbrainz.org/ws/2/y".to_owned())
        );
        for relative in ["ws/2/y", "//elsewhere.example/y", ""] {
            assert_eq!(resolve(here, relative), None, "{relative:?}");
        }
    }

    /// The jitter draws from xorshift64 (13, 7, 17) and stays under the
    /// backoff ceiling.
    #[test]
    fn jitter_follows_xorshift64() {
        let call = |seed| {
            Call::new(
                Arc::new(Shared::new(settings())),
                HttpRequest::new(Method::Get, "https://musicbrainz.org/ws/2/x"),
                None,
                Instant::now(),
                Duration::from_secs(60),
            )
            .with_seed(seed)
        };
        // Seeds are made odd, so never zero.
        for (seed, state) in [(1, 1_082_269_761_u64), (2, 3_246_809_283)] {
            let mut c = call(seed);
            let ceiling = c.shared.settings.retry.backoff_ceiling(c.attempts);
            let ceiling_ms = u64::try_from(ceiling.as_millis()).unwrap();
            let drawn = c.jitter();
            assert_eq!(c.rng, state, "seed {seed}");
            assert_eq!(
                drawn,
                Duration::from_millis(state % (ceiling_ms + 1)),
                "seed {seed}"
            );
            assert!(!drawn.is_zero());
        }
        let mut c = call(1);
        c.jitter();
        c.jitter();
        assert_eq!(c.rng, 1_152_992_998_833_853_505);
    }

    #[test]
    fn redirects_keep_https_and_the_origin() {
        let r = run(
            settings(),
            Method::Get,
            vec![
                Resp(307, &[("location", "/ws/2/artist/y?fmt=json")]),
                Resp(
                    301,
                    &[("location", "https://musicbrainz.org/ws/2/artist/z")],
                ),
                Resp(200, &[]),
            ],
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(
            r.sent[1].1.url,
            "https://musicbrainz.org/ws/2/artist/y?fmt=json"
        );
        assert!(r.sent[1].1.header("authorization").is_some());
        assert_eq!(r.sent[2].1.url, "https://musicbrainz.org/ws/2/artist/z");
        assert!(r.sent[2].1.header("authorization").is_some());

        // Another host, or another port: refused, nothing sent there.
        let elsewhere: [&'static [(&str, &str)]; 2] = [
            &[("location", "https://mirror.example/ws/2/artist/y")],
            &[("location", "https://musicbrainz.org:8443/ws/2/artist/y")],
        ];
        for headers in elsewhere {
            let r = run(settings(), Method::Post, vec![Resp(307, headers)]);
            assert!(
                matches!(&r.result, Err(Error::Redirect { reason, .. }) if reason.contains("musicbrainz.org")),
                "{headers:?}: {:?}",
                r.result
            );
            assert_eq!(r.sent.len(), 1);
        }

        let r = run(
            settings(),
            Method::Get,
            vec![Resp(302, &[("location", "http://musicbrainz.org/x")])],
        );
        assert!(matches!(r.result, Err(Error::Redirect { .. })));

        let loop_script = (0..7)
            .map(|_| Resp(302, &[("location", "/again")]))
            .collect();
        let r = run(settings(), Method::Get, loop_script);
        assert!(matches!(r.result, Err(Error::Redirect { .. })));
        assert_eq!(r.sent.len(), 6);
    }

    #[test]
    fn search_pause_does_not_consume_lookup_slots() {
        let start = Instant::now();
        let shared = Arc::new(Shared::new(settings()));
        let mut search = Call::new(
            Arc::clone(&shared),
            HttpRequest::new(
                Method::Get,
                "https://musicbrainz.org/ws/2/artist?fmt=json&query=x",
            ),
            None,
            start,
            Duration::from_secs(90),
        );
        assert!(matches!(
            search.advance(Event::Ready, Clock::at(start)),
            Step::Send(..)
        ));
        let mut headers = crate::transport::Headers::new();
        headers.push("x-ratelimit-zone", "search");
        headers.push("retry-after", "1");
        let refused = Event::Response(RawResponse::new(503, headers, vec![]));
        assert!(matches!(
            search.advance(refused, Clock::at(start)),
            Step::Wait(_)
        ));
        assert!(
            matches!(search.advance(Event::Ready,Clock::at(start+Duration::from_secs(1))),Step::Wait(d) if d==Duration::from_secs(29))
        );
        let lookup = run_shared(&shared, Method::Get, vec![Resp(200, &[])], start);
        assert_eq!(lookup.elapsed, Duration::from_secs(2));
        assert!(matches!(
            search.advance(Event::Ready, Clock::at(start + Duration::from_secs(30))),
            Step::Send(..)
        ));
    }

    #[test]
    fn user_agent_refusal_blocks_retries_and_later_calls() {
        let start = Instant::now();
        let shared = Arc::new(Shared::new(settings()));
        let first = run_shared(
            &shared,
            Method::Get,
            vec![Resp(503, &[("x-ratelimit-zone", "ua")])],
            start,
        );
        assert_eq!(first.sent.len(), 1);
        let next = run_shared(&shared, Method::Get, vec![], start);
        assert!(matches!(
            next.result,
            Err(Error::RateLimited {
                scope: RateLimitScope::UserAgent,
                ..
            })
        ));
        let other = UserAgent::new("Other", "1", Contact::email("other@example.org")).unwrap();
        assert!(
            shared
                .limiter
                .as_ref()
                .unwrap()
                .paused(start, false, Some(other.as_str()))
                .is_none()
        );
        let later = run_shared(
            &shared,
            Method::Get,
            vec![Resp(200, &[])],
            start + Duration::from_secs(300),
        );
        assert!(later.result.is_ok());
    }

    #[test]
    fn global_backoff_caps_and_resets_without_changing_the_ip_budget() {
        let start = Instant::now();
        let shared = Arc::new(Shared::new(Settings {
            deadline: Duration::from_secs(300),
            ..settings()
        }));
        let headers = &[("x-ratelimit-zone", "global"), ("retry-after", "1")][..];
        let mut script: Vec<_> = (0..7).map(|_| Resp(503, headers)).collect();
        script.push(Resp(200, &[]));
        let r = run_shared(&shared, Method::Get, script, start);
        let gaps: Vec<_> = r
            .sent
            .windows(2)
            .map(|pair| pair[1].0.duration_since(pair[0].0))
            .collect();
        assert_eq!(gaps, [3, 5, 9, 15, 31, 61, 61].map(Duration::from_secs));
        let stats = shared.limiter.as_ref().unwrap().stats();
        assert_eq!(stats.interval, Duration::from_secs(2));
        assert_eq!(stats.mode, ThrottleMode::Nominal);
        let next = run_shared(
            &shared,
            Method::Get,
            vec![Resp(503, headers), Resp(200, &[])],
            start + Duration::from_secs(200),
        );
        assert_eq!(next.elapsed, Duration::from_secs(3));
    }

    /// The server refuses everything in the second half of every two seconds.
    /// Whenever a call starts, one retry must be enough.
    #[test]
    fn global_refusals_do_not_repeat_in_every_window() {
        let is_full = |elapsed: Duration| elapsed.as_millis() % 2000 >= 1000;
        let headers = [("x-ratelimit-zone", "global"), ("retry-after", "1")];
        for offset in (0..2000).step_by(50).map(Duration::from_millis) {
            let shared = Arc::new(Shared::new(settings()));
            let request = HttpRequest::new(Method::Get, "https://musicbrainz.org/ws/2/x");
            let start = Instant::now();
            let deadline = shared.settings.deadline;
            let mut call = Call::new(shared, request, None, start, deadline);
            let (mut elapsed, mut refusals) = (Duration::ZERO, 0);
            let mut event = Event::Ready;
            loop {
                match call.advance(event, Clock::at(start + elapsed)) {
                    Step::Wait(wait) => {
                        elapsed += wait;
                        event = Event::Ready;
                    }
                    Step::Send(..) if is_full(offset + elapsed) => {
                        refusals += 1;
                        let headers = headers.into_iter().collect();
                        event = Event::Response(RawResponse::new(503, headers, vec![]));
                    }
                    Step::Send(..) => break,
                    Step::Done(result) => unreachable!("{offset:?} into a window: {result:?}"),
                }
            }
            assert!(
                refusals <= 1,
                "{refusals} refusals, {offset:?} into a window"
            );
        }
    }

    #[test]
    fn global_delay_outlives_the_failed_call() {
        let start = Instant::now();
        let shared = Arc::new(Shared::new(settings()));
        let r = run_shared(
            &shared,
            Method::Get,
            vec![Resp(
                503,
                &[("x-ratelimit-zone", "global"), ("retry-after", "90")],
            )],
            start,
        );
        assert!(r.result.is_err());
        assert_eq!(r.elapsed, Duration::ZERO);
        let later = run_shared(&shared, Method::Get, vec![Resp(200, &[])], start);
        assert_eq!(later.elapsed, Duration::from_secs(90));
    }

    type Answer = (u16, &'static [(&'static str, &'static str)]);
    /// Send times of a call since the start, and its final status.
    type BurstCall = (Vec<Duration>, Result<u16, Error>);

    /// Drives `calls` calls started together at `start` against a server
    /// that gives the `answers` in order, then `200`, each 300 ms after the
    /// request. Returns, per call, its send times since `start` and its
    /// final status.
    fn run_burst(
        shared: &Arc<Shared>,
        calls: usize,
        answers: &[Answer],
        start: Instant,
    ) -> Vec<BurstCall> {
        let latency = Duration::from_millis(300);
        let mut answers: VecDeque<_> = answers.iter().copied().collect();
        let mut sends: Vec<Vec<Duration>> = vec![vec![]; calls];
        let mut results: Vec<Option<Result<u16, Error>>> = (0..calls).map(|_| None).collect();
        let mut running: Vec<Call> = (0..calls)
            .map(|_| {
                let request = HttpRequest::new(
                    Method::Get,
                    "https://musicbrainz.org/ws/2/artist/x?fmt=json",
                );
                let limit = shared.settings.deadline;
                Call::new(Arc::clone(shared), request, None, start, limit)
            })
            .collect();
        // (time since start, call, response to deliver)
        let mut events: Vec<(Duration, usize, Option<Answer>)> =
            (0..calls).map(|i| (Duration::ZERO, i, None)).collect();
        while !events.is_empty() {
            events.sort_by_key(|(t, i, _)| (*t, *i));
            let (t, i, answer) = events.remove(0);
            let event = answer.map_or(Event::Ready, |(status, headers)| {
                Event::Response(RawResponse::new(
                    status,
                    headers.iter().copied().collect(),
                    vec![],
                ))
            });
            let clock = Clock {
                mono: start + t,
                wall: SystemTime::UNIX_EPOCH + t,
            };
            match running[i].advance(event, clock) {
                Step::Wait(d) => events.push((t + d, i, None)),
                Step::Send(..) => {
                    sends[i].push(t);
                    let answer = answers.pop_front().unwrap_or((200, &[]));
                    events.push((t + latency, i, Some(answer)));
                }
                Step::Done(result) => results[i] = Some(result.map(|r| r.status)),
            }
        }
        sends
            .into_iter()
            .zip(results)
            .map(|(sends, result)| (sends, result.expect("every call ends")))
            .collect()
    }

    /// Regression: a refusal used to send the calls already queued inside
    /// the pause to the end of the queue, where they ran out of deadline.
    /// They now keep their place, the queue moving later as a whole.
    #[test]
    fn queued_calls_keep_their_place_after_a_global_refusal() {
        let shared = Arc::new(Shared::new(Settings {
            deadline: Duration::from_secs(12),
            ..settings()
        }));
        let start = Instant::now();
        let refused: Answer = (503, &[("x-ratelimit-zone", "global"), ("retry-after", "1")]);
        let runs = run_burst(&shared, 5, &[refused], start);
        for (i, (_, result)) in runs.iter().enumerate() {
            assert!(matches!(result, Ok(200)), "call {i}: {result:?}");
        }
        let ms = Duration::from_millis;
        // Slots at 0, 2, 4, 6 and 8 s; the refusal at 0.3 s pauses the host
        // until 3.3 s: the queue moves by 1.3 s, in the same order, and the
        // refused call retries after it.
        let sends: Vec<_> = runs.iter().map(|(sends, _)| sends.clone()).collect();
        assert_eq!(sends[0], [ms(0), ms(11_300)]);
        for (i, slot) in [(1, 3_300), (2, 5_300), (3, 7_300), (4, 9_300)] {
            assert_eq!(sends[i], [ms(slot)], "call {i}");
        }
        assert_eq!(shared.limiter.as_ref().unwrap().stats().queued, 0);
    }

    #[test]
    fn global_pause_honours_retry_after_and_the_call_deadline() {
        let headers = &[("x-ratelimit-zone", "global"), ("retry-after", "9")][..];
        let r = run(
            settings(),
            Method::Get,
            vec![Resp(503, headers), Resp(200, &[])],
        );
        assert_eq!(r.elapsed, Duration::from_secs(9));
        let short = Settings {
            deadline: Duration::from_secs(1),
            ..settings()
        };
        let r = run(
            short,
            Method::Get,
            vec![Resp(429, &[("x-ratelimit-zone", "global")])],
        );
        assert_eq!(r.sent.len(), 1);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                scope: RateLimitScope::Global,
                ..
            })
        ));
    }

    #[test]
    fn global_waits_and_ip_recovers_slowly() {
        let global = run(
            settings(),
            Method::Get,
            vec![
                Resp(503, &[("x-ratelimit-zone", "global"), ("retry-after", "1")]),
                Resp(200, &[]),
            ],
        );
        assert_eq!(global.elapsed, Duration::from_secs(3));
        let shared = Arc::new(Shared::new(settings()));
        let start = Instant::now();
        let limiter = shared.limiter.as_ref().unwrap();
        limiter.record_scoped(
            Adjust::SlowDown { min_wait: None },
            start,
            RateLimitScope::Ip,
            None,
        );
        limiter.record(Adjust::Success, start + Duration::from_secs(20));
        assert_eq!(limiter.stats().interval, Duration::from_secs(4));
        limiter.record(Adjust::Success, start + Duration::from_secs(60));
        assert_eq!(limiter.stats().interval, Duration::from_secs(2));
    }

    /// The scope of the last 503 reaches the callback and the
    /// final error, including a deadline failure without a response.
    #[test]
    fn the_scope_of_the_last_refusal_is_reported() {
        let seen = Arc::new(Mutex::new(vec![]));
        let seen2 = Arc::clone(&seen);
        let s = Settings {
            deadline: Duration::from_secs(6),
            on_rate_limited: Some(Arc::new(move |i: &RateLimitInfo| {
                seen2.lock().unwrap().push((i.scope, i.zone.clone()));
            })),
            ..settings()
        };
        let global = &[("retry-after", "1"), ("x-ratelimit-zone", "global")][..];
        let ip = &[("retry-after", "1"), ("x-ratelimit-zone", "ip")][..];
        // The third attempt would come after the deadline: it fails
        // without sending, with the scope of the last refusal.
        let script = vec![Resp(503, ip), Resp(503, global)];
        let r = run(s, Method::Get, script);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                scope: RateLimitScope::Global,
                cause: RateLimitCause::NoSlotBeforeDeadline,
                ..
            })
        ));
        assert_eq!(
            *seen.lock().unwrap(),
            vec![
                (RateLimitScope::Ip, Some("ip".to_owned())),
                (RateLimitScope::Global, Some("global".to_owned()))
            ]
        );
        // No refusal at all: unknown.
        let s = Settings {
            deadline: Duration::from_secs(5),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let t0 = Instant::now();
        saturate(&shared, t0);
        let r = run_shared(&shared, Method::Get, vec![], t0);
        assert!(matches!(
            r.result,
            Err(Error::RateLimited {
                scope: RateLimitScope::Unknown,
                saturated: true,
                ..
            })
        ));
    }

    #[test]
    fn rate_limit_callback_and_shared_slowdown() {
        let seen = Arc::new(Mutex::new(vec![]));
        let seen2 = Arc::clone(&seen);
        let s = Settings {
            on_rate_limited: Some(Arc::new(move |i: &RateLimitInfo| {
                seen2.lock().unwrap().push((i.new_interval, i.saturated));
            })),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let r = run_shared(
            &shared,
            Method::Get,
            vec![Resp(503, &[]), Resp(200, &[])],
            Instant::now(),
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(*seen.lock().unwrap(), vec![(Duration::from_secs(4), false)]);
        assert_eq!(
            shared.limiter.as_ref().unwrap().stats().mode,
            crate::throttle::ThrottleMode::Slowed
        );
    }

    /// Hands out `t1`, then `t2` once `t1` is rejected; counts the calls.
    #[derive(Default)]
    struct Rotating {
        rejected: Mutex<Vec<String>>,
        renew: bool,
    }

    impl TokenSource for Rotating {
        fn token(&self) -> Result<SecretString, TokenError> {
            let n = self.rejected.lock().unwrap().len();
            Ok(SecretString::new(format!("t{}", n + 1)))
        }

        fn rejected(&self, token: &SecretString) -> bool {
            self.rejected
                .lock()
                .unwrap()
                .push(token.expose().to_owned());
            self.renew
        }
    }

    fn run_with(source: Arc<Rotating>, method: Method, script: Vec<Scripted>) -> Run {
        let shared = Arc::new(Shared::new(settings()));
        run_auth(
            &shared,
            method,
            script,
            Instant::now(),
            Some(Auth::from_source(source)),
        )
    }

    #[test]
    fn a_401_is_retried_once_with_a_new_token_through_the_limiter() {
        let source = Arc::new(Rotating {
            renew: true,
            ..Rotating::default()
        });
        // A write, too: the server refuses before processing.
        let r = run_with(
            Arc::clone(&source),
            Method::Post,
            vec![Resp(401, &[]), Resp(200, &[])],
        );
        assert_eq!(r.result.unwrap().status, 200);
        assert_eq!(r.sent[0].1.header("authorization"), Some("Bearer t1"));
        assert_eq!(r.sent[1].1.header("authorization"), Some("Bearer t2"));
        assert_eq!(*source.rejected.lock().unwrap(), ["t1"]);
        // The retry waited for its slot like any other request.
        assert!(r.sent[1].0 - r.sent[0].0 >= Duration::from_secs(2));

        // Only once: a second 401 is final.
        let source = Arc::new(Rotating {
            renew: true,
            ..Rotating::default()
        });
        let r = run_with(
            Arc::clone(&source),
            Method::Get,
            vec![Resp(401, &[]), Resp(401, &[])],
        );
        let resp = r.result.unwrap();
        assert!(crate::error::from_status(&resp).is_unauthorized());
        assert_eq!(r.sent.len(), 2);
        assert_eq!(*source.rejected.lock().unwrap(), ["t1"]);
    }

    #[test]
    fn a_401_is_final_when_the_source_has_nothing_new() {
        let source = Arc::new(Rotating::default());
        let r = run_with(Arc::clone(&source), Method::Get, vec![Resp(401, &[])]);
        assert_eq!(r.result.unwrap().status, 401);
        assert_eq!(r.sent.len(), 1);
        assert_eq!(*source.rejected.lock().unwrap(), ["t1"]);

        // A public request has no token to renew.
        let shared = Arc::new(Shared::new(settings()));
        let r = run_auth(
            &shared,
            Method::Get,
            vec![Resp(401, &[])],
            Instant::now(),
            None,
        );
        assert_eq!(r.sent.len(), 1);
        assert_eq!(r.sent[0].1.header("authorization"), None);
    }

    #[test]
    fn a_failing_source_sends_nothing() {
        struct Broken;
        impl TokenSource for Broken {
            fn token(&self) -> Result<SecretString, TokenError> {
                Err(TokenError::msg("signed out"))
            }
        }
        let shared = Arc::new(Shared::new(settings()));
        let auth = Auth::from_source(Arc::new(Broken));
        let r = run_auth(&shared, Method::Get, vec![], Instant::now(), Some(auth));
        assert!(matches!(r.result, Err(Error::Token(ref e)) if e.to_string() == "signed out"));
        assert!(r.sent.is_empty());
    }

    #[test]
    fn token_is_never_in_debug_output() {
        let r = run(settings(), Method::Get, vec![Resp(200, &[])]);
        let dbg = format!("{:?}", r.sent[0].1);
        assert!(!dbg.contains("Bearer t"));
        let _ = SecretString::new("unused");
    }

    /// 503 storm: every request eventually succeeds
    /// before its deadline, and the interval returns to nominal in ≤ 3 min.
    #[test]
    fn storm_of_503_is_absorbed() {
        let s = Settings {
            retry: RetryPolicy::default().with_max_attempts(10),
            ..settings()
        };
        let shared = Arc::new(Shared::new(s));
        let mut now = Instant::now();
        // 20 requests during the storm: each gets two 503 before a 200.
        for _ in 0..20 {
            let r = run_shared(
                &shared,
                Method::Get,
                vec![Resp(503, &[]), Resp(503, &[]), Resp(200, &[])],
                now,
            );
            assert_eq!(r.result.unwrap().status, 200);
            now += r.elapsed;
        }
        let limiter = shared.limiter.as_ref().unwrap();
        assert_eq!(limiter.stats().interval, Duration::from_secs(8));
        let storm_end = now;
        for _ in 0..1_000 {
            if limiter.stats().mode == crate::throttle::ThrottleMode::Nominal {
                break;
            }
            let r = run_shared(&shared, Method::Get, vec![Resp(200, &[])], now);
            assert!(r.result.is_ok());
            now += r.elapsed;
        }
        assert!(
            now - storm_end <= Duration::from_secs(180),
            "{:?}",
            now - storm_end
        );
    }

    #[cfg(feature = "oauth")]
    mod renewal {
        #![allow(clippy::panic, reason = "tests")]
        use super::Scripted::Json;
        use super::*;
        use crate::auth::{OAuthTokens, RefreshingToken};

        const TOKEN_URL: &str = "https://metabrainz.org/oauth2/token";
        const RENEWED: &str = r#"{"access_token":"meba_a2","token_type":"Bearer",
            "expires_in":3600,"refresh_token":"meba_r2"}"#;

        fn refreshing(expired: bool) -> (RefreshingToken, Arc<Mutex<Vec<OAuthTokens>>>) {
            let saved = Arc::new(Mutex::new(Vec::new()));
            let log = Arc::clone(&saved);
            let mut tokens =
                OAuthTokens::new(SecretString::new("meba_a1"), SecretString::new("meba_r1"));
            if expired {
                // The wall clock of these tests is the epoch.
                tokens = tokens.with_expiry(SystemTime::UNIX_EPOCH);
            }
            let token = RefreshingToken::new("id", SecretString::new("s"), tokens, move |t| {
                log.lock().unwrap().push(t.clone());
            });
            (token, saved)
        }

        fn run_with(token: &RefreshingToken, script: Vec<Scripted>) -> Run {
            let shared = Arc::new(Shared::new(settings()));
            let auth = Auth::refreshing(token.clone());
            run_auth(&shared, Method::Post, script, Instant::now(), Some(auth))
        }

        #[test]
        fn an_expired_token_is_renewed_before_the_request() {
            let (token, saved) = refreshing(true);
            let r = run_with(&token, vec![Json(200, RENEWED), Resp(200, &[])]);
            assert_eq!(r.result.unwrap().status, 200);
            assert_eq!(r.sent.len(), 2);
            assert_eq!(r.sent[0].1.url, TOKEN_URL);
            assert_eq!(r.sent[0].1.header("authorization"), None);
            assert_eq!(r.sent[1].1.header("authorization"), Some("Bearer meba_a2"));
            let saved = saved.lock().unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].refresh_token.expose(), "meba_r2");

            // Fresh now: the next request goes straight out.
            let r = run_with(&token, vec![Resp(200, &[])]);
            assert_eq!(r.sent.len(), 1);
            assert_eq!(r.sent[0].1.header("authorization"), Some("Bearer meba_a2"));
        }

        /// A token issued with no lifetime left is still used: one renewal,
        /// then the request, instead of renewals in a loop until the
        /// deadline.
        #[test]
        fn a_zero_lifetime_renews_once_then_sends() {
            const NO_LIFETIME: &str = r#"{"access_token":"meba_a2","token_type":"Bearer",
                "expires_in":0,"refresh_token":"meba_r2"}"#;
            let (token, saved) = refreshing(true);
            let r = run_with(&token, vec![Json(200, NO_LIFETIME), Resp(200, &[])]);
            assert_eq!(r.result.unwrap().status, 200);
            assert_eq!(r.sent.len(), 2);
            assert_eq!(r.sent[0].1.url, TOKEN_URL);
            assert_eq!(r.sent[1].1.header("authorization"), Some("Bearer meba_a2"));
            assert_eq!(saved.lock().unwrap().len(), 1);

            // Rejected afterwards: renewed once more, retried once.
            let r = run_with(
                &token,
                vec![Resp(401, &[]), Json(200, RENEWED), Resp(200, &[])],
            );
            assert_eq!(r.result.unwrap().status, 200);
            assert_eq!(r.sent.len(), 3);
            assert_eq!(r.sent[1].1.url, TOKEN_URL);
        }

        #[test]
        fn a_401_renews_the_token_and_retries_once() {
            let (token, saved) = refreshing(false);
            let r = run_with(
                &token,
                vec![Resp(401, &[]), Json(200, RENEWED), Resp(200, &[])],
            );
            assert_eq!(r.result.unwrap().status, 200);
            assert_eq!(r.sent[0].1.header("authorization"), Some("Bearer meba_a1"));
            assert_eq!(r.sent[1].1.url, TOKEN_URL);
            assert_eq!(r.sent[2].1.header("authorization"), Some("Bearer meba_a2"));
            assert_eq!(saved.lock().unwrap().len(), 1);

            // Rejected again after renewal: final, no second renewal.
            let r = run_with(
                &token,
                vec![Resp(401, &[]), Json(200, RENEWED), Resp(401, &[])],
            );
            assert_eq!(r.result.unwrap().status, 401);
            assert_eq!(r.sent.len(), 3);
        }

        #[test]
        fn a_refused_refresh_token_fails_every_request_without_sending() {
            let (token, saved) = refreshing(true);
            let r = run_with(&token, vec![Json(400, r#"{"error":"invalid_grant"}"#)]);
            assert!(
                matches!(r.result, Err(Error::Token(ref e)) if e.to_string().contains("sign in again"))
            );
            assert_eq!(r.sent.len(), 1);
            let r = run_with(&token, vec![]);
            assert!(matches!(r.result, Err(Error::Token(_))));
            assert!(r.sent.is_empty());
            assert!(saved.lock().unwrap().is_empty());
        }

        #[test]
        fn a_failed_renewal_is_tried_again_by_the_next_request() {
            let (token, _) = refreshing(true);
            let r = run_with(&token, vec![Fail(TransportErrorKind::Connect)]);
            assert!(
                matches!(r.result, Err(Error::Token(ref e)) if e.to_string().contains("renewal failed"))
            );
            let r = run_with(&token, vec![Json(200, RENEWED), Resp(200, &[])]);
            assert_eq!(r.result.unwrap().status, 200);
        }

        /// A renewal that may pass on a new attempt is retryable, and keeps
        /// its cause; a refusal or a TLS failure is not.
        #[test]
        fn a_renewal_failure_says_whether_to_retry() {
            use std::error::Error as _;
            let (token, _) = refreshing(true);
            let err = run_with(&token, vec![Fail(TransportErrorKind::Connect)])
                .result
                .unwrap_err();
            assert!(err.is_retryable(), "{err:?}");
            let Error::Token(e) = &err else {
                panic!("{err:?}")
            };
            assert!(e.is_transient());
            assert_eq!(e.to_string(), "token renewal failed: connection failed");
            let cause = e
                .source()
                .unwrap()
                .downcast_ref::<TransportError>()
                .unwrap();
            assert_eq!(cause.kind(), TransportErrorKind::Connect);

            let err = run_with(&token, vec![Fail(TransportErrorKind::Tls)])
                .result
                .unwrap_err();
            assert!(!err.is_retryable(), "{err:?}");

            // Sent, but no answer: the server may have rotated the refresh
            // token, so the outcome is unknown, not retryable, and said so.
            for kind in [TransportErrorKind::Timeout, TransportErrorKind::Io] {
                let err = run_with(&token, vec![Fail(kind)]).result.unwrap_err();
                assert!(!err.is_retryable(), "{kind:?}: {err:?}");
                let Error::Token(e) = &err else {
                    panic!("{err:?}")
                };
                assert!(e.to_string().contains("may have renewed"), "{e}");
                let cause = e
                    .source()
                    .unwrap()
                    .downcast_ref::<TransportError>()
                    .unwrap();
                assert_eq!(cause.kind(), kind);
            }

            for status in [429, 500, 503] {
                let err = run_with(&token, vec![Json(status, "{}")])
                    .result
                    .unwrap_err();
                assert!(err.is_retryable(), "{status}: {err:?}");
            }
            let err = run_with(&token, vec![Json(400, r#"{"error":"invalid_request"}"#)])
                .result
                .unwrap_err();
            assert!(!err.is_retryable(), "{err:?}");
            let err = run_with(&token, vec![Json(400, r#"{"error":"invalid_grant"}"#)])
                .result
                .unwrap_err();
            assert!(!err.is_retryable(), "{err:?}");
        }

        #[test]
        fn one_renewal_at_a_time() {
            let (token, saved) = refreshing(true);
            let shared = Arc::new(Shared::new(settings()));
            let request = HttpRequest {
                method: Method::Get,
                url: "https://musicbrainz.org/ws/2/artist/x?fmt=json".to_owned(),
                headers: vec![],
                body: None,
            };
            let start = Instant::now();
            let clock = |mono| Clock {
                mono,
                wall: SystemTime::UNIX_EPOCH,
            };
            let new_call = || {
                Call::new(
                    Arc::clone(&shared),
                    request.clone(),
                    Some(Auth::refreshing(token.clone())),
                    start,
                    Duration::from_secs(120),
                )
            };
            let (mut a, mut b) = (new_call(), new_call());
            let Step::Send(renewal, _) = a.advance(Event::Ready, clock(start)) else {
                panic!("a renews");
            };
            assert_eq!(renewal.url, TOKEN_URL);
            let Step::Wait(d) = b.advance(Event::Ready, clock(start)) else {
                panic!("b waits");
            };
            let ok = RawResponse::new(200, Headers::new(), RENEWED.into());
            // `a` goes on to its own request, `b` too once it looks again.
            assert!(matches!(
                a.advance(Event::Response(ok), clock(start)),
                Step::Send(..)
            ));
            let mut now = start + d;
            let mut step = b.advance(Event::Ready, clock(now));
            while let Step::Wait(w) = step {
                now += w;
                step = b.advance(Event::Ready, clock(now));
            }
            let Step::Send(req, _) = step else {
                panic!("b sends");
            };
            assert_eq!(req.header("authorization"), Some("Bearer meba_a2"));
            assert_eq!(saved.lock().unwrap().len(), 1);

            // A call dropped while renewing lets the next one renew.
            assert!(
                Auth::refreshing(token.clone())
                    .source
                    .rejected(&SecretString::new("meba_a2"))
            );
            let mut c = new_call();
            assert!(matches!(
                c.advance(Event::Ready, clock(now)),
                Step::Send(..)
            ));
            drop(c);
            let mut d = new_call();
            let Step::Send(again, _) = d.advance(Event::Ready, clock(now)) else {
                panic!("d renews");
            };
            assert_eq!(again.url, TOKEN_URL);
        }

        /// A deadline shorter than the renewal does not cut it short: the
        /// renewed tokens are kept even though the call then fails.
        #[test]
        fn the_deadline_does_not_cut_a_renewal_short() {
            let (token, saved) = refreshing(true);
            let shared = Arc::new(Shared::new(settings()));
            let request = HttpRequest::new(
                Method::Post,
                "https://musicbrainz.org/ws/2/tag?client=t-1&fmt=json",
            );
            let start = Instant::now();
            let clock = |mono| Clock {
                mono,
                wall: SystemTime::UNIX_EPOCH,
            };
            let deadline = Duration::from_secs(2);
            let mut call = Call::new(
                Arc::clone(&shared),
                request,
                Some(Auth::refreshing(token.clone())),
                start,
                deadline,
            );
            let Step::Send(renewal, timeouts) = call.advance(Event::Ready, clock(start)) else {
                panic!("renews");
            };
            assert_eq!(renewal.url, TOKEN_URL);
            assert_eq!(timeouts, shared.settings.timeouts);
            assert!(timeouts.total() > deadline);

            // The token endpoint answers after the deadline.
            let ok = RawResponse::new(200, Headers::new(), RENEWED.into());
            let late = start + Duration::from_secs(5);
            let Step::Done(result) = call.advance(Event::Response(ok), clock(late)) else {
                panic!("the call is over");
            };
            assert!(
                matches!(
                    result,
                    Err(Error::RateLimited {
                        cause: RateLimitCause::NoSlotBeforeDeadline,
                        ..
                    })
                ),
                "{result:?}"
            );
            let saved = saved.lock().unwrap();
            assert_eq!(saved.len(), 1);
            assert_eq!(saved[0].refresh_token.expose(), "meba_r2");
            assert_eq!(token.tokens().access_token.expose(), "meba_a2");
        }
    }
}
