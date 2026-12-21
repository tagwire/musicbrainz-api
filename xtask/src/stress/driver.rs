use super::{
    model::{Gate, World},
    server::Server,
    *,
};
use crate::{Case, RawGet, project};
use musicbrainz_api::{ClientBuilder, Error, RateLimitCause, config::*, transport::*};
use musicbrainz_api_reqwest::ReqwestTransport;
use musicbrainz_api_ureq::UreqTransport;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    sync::Semaphore,
    time::{Instant, sleep},
};

#[derive(Serialize, Deserialize, Default, Debug, Clone)]
pub(super) struct Attempt {
    pub at: u64,
    pub ms: u64,
    pub status: u16,
    pub error: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    pub retry: String,
    pub zone: String,
    pub gap: u64,
}
#[derive(Serialize, Deserialize, Debug)]
pub(super) struct Call {
    pub id: usize,
    pub start: u64,
    pub ms: u64,
    pub outcome: String,
    pub attempts: Vec<Attempt>,
    pub queued: usize,
    pub interval: u64,
    pub mode: String,
    pub search: bool,
}
#[derive(Default)]
pub(super) struct Log {
    pub calls: Vec<Call>,
    pub elapsed: u64,
    pub halt: bool,
}
struct Shared {
    c: Config,
    start: Instant,
    issued: AtomicUsize,
    sent: AtomicUsize,
    halt: std::sync::atomic::AtomicBool,
    log: Mutex<Log>,
    world: Mutex<World>,
    gate: Mutex<Gate>,
    slots: Semaphore,
    queue: tokio::sync::Mutex<()>,
}
impl Shared {
    fn now(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }
    fn live(&self) -> bool {
        self.c.mode == "live"
    }
    fn experiment(&self) -> bool {
        self.c.strategy != "current"
    }
}
#[derive(Clone)]
struct Worker {
    shared: Arc<Shared>,
    attempts: Arc<Mutex<Vec<Attempt>>>,
}
type Response = std::result::Result<RawResponse, TransportError>;
// Inspect typed causes only. Display strings can contain URLs or credentials.
fn diagnostic(error: &TransportError) -> String {
    use std::error::Error as _;
    let mut source = error.source();
    while let Some(cause) = source {
        let io = match cause.downcast_ref::<ureq::Error>() {
            Some(ureq::Error::Io(e)) => Some(e),
            Some(ureq::Error::HostNotFound) => return "DNS host not found".into(),
            Some(ureq::Error::ConnectionFailed) => return "Connection failed".into(),
            Some(ureq::Error::Timeout(phase)) => return format!("Timeout during {phase:?}"),
            _ => cause.downcast_ref::<std::io::Error>(),
        };
        if let Some(e) = io {
            return match e.raw_os_error() {
                Some(code) => format!("{:?} (OS error {code})", e.kind()),
                None => format!("{:?}", e.kind()),
            };
        }
        source = cause.source();
    }
    error.to_string()
}

impl Worker {
    fn record(&self, at: u64, gap: u64, r: &Response) {
        let mut a = Attempt {
            at,
            ms: self.shared.now() - at,
            gap,
            ..Default::default()
        };
        match r {
            Ok(v) => {
                a.status = v.status;
                a.retry = v.headers.get("retry-after").unwrap_or_default().into();
                a.zone = v
                    .headers
                    .get("x-ratelimit-zone")
                    .or_else(|| v.headers.get("x-ratelimit-who"))
                    .unwrap_or_default()
                    .into()
            }
            Err(e) => {
                a.error = format!("{:?}", e.kind());
                a.detail = diagnostic(e);
                if self.shared.live() {
                    eprintln!(
                        "Transport failure after {} ms: {} / {}",
                        a.ms, a.error, a.detail
                    );
                }
            }
        }
        self.attempts.lock().unwrap().push(a);
    }
    fn next(&self) -> Option<(usize, u64, Case)> {
        let s = &self.shared;
        let start = s.now();
        let id = s.issued.fetch_add(1, Ordering::Relaxed);
        if s.live() && s.sent.load(Ordering::Relaxed) >= s.c.requests {
            return None;
        }
        if start >= s.c.duration_ms || id >= s.c.requests {
            return None;
        }
        let search = s.c.scenario == "search-overload" && id & 1 == 0;
        let mbids = [
            "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
            "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d",
            "83d91898-7763-47d7-b03b-b92132375c47",
        ];
        let case = Case {
            file: String::new(),
            local: false,
            status: 200,
            inc: vec![],
            path: if search {
                vec!["artist".into()]
            } else {
                vec!["artist".into(), mbids[id % mbids.len()].into()]
            },
            query: if search {
                vec![("query".into(), "artist:Nirvana".into())]
            } else {
                vec![]
            },
        };
        Some((id, start, case))
    }
    fn finish(
        &self,
        id: usize,
        start: u64,
        r: Option<std::result::Result<RawResponse, Error>>,
        stats: Option<ThrottleStats>,
    ) -> bool {
        let s = &self.shared;
        let attempts = std::mem::take(&mut *self.attempts.lock().unwrap());
        let outcome = if s.live()
            && s.halt.load(Ordering::Relaxed)
            && attempts
                .last()
                .is_some_and(|a| matches!(a.status, 429 | 503))
        {
            "refused"
        } else if let Some(result) = r {
            match result {
                Ok(v) if v.status == 200 => "ok",
                Ok(_) => "status",
                Err(Error::RateLimited {
                    cause: RateLimitCause::NoSlotBeforeDeadline,
                    ..
                }) => "deadline",
                Err(Error::RateLimited { .. }) => "refused",
                // A shortened final timeout or a blocked extra attempt ends
                // this window, not the rest of the hourly schedule.
                Err(Error::Transport(e))
                    if (e.kind() == TransportErrorKind::Timeout
                        && s.now().saturating_add(1) >= s.c.duration_ms)
                        || (s.live()
                            && e.kind() == TransportErrorKind::Other
                            && (s.now() >= s.c.duration_ms
                                || s.sent.load(Ordering::Relaxed) >= s.c.requests)) =>
                {
                    "deadline"
                }
                Err(Error::Transport(_)) => "transport",
                Err(_) => "other",
            }
        } else if s.c.scenario == "cancellation" {
            "cancelled"
        } else {
            "deadline"
        };
        let (queued, interval, mode) = stats.map_or_else(
            || (0, s.gate.lock().unwrap().gap, "Experimental".into()),
            |v| {
                (
                    v.queued,
                    v.interval.as_millis() as u64,
                    format!("{:?}", v.mode),
                )
            },
        );
        let stop = (attempts.is_empty() && outcome != "cancelled" && s.now() == start)
            || s.live() && outcome != "ok";
        s.log.lock().unwrap().calls.push(Call {
            id,
            start,
            ms: s.now() - start,
            outcome: outcome.into(),
            attempts,
            queued,
            interval,
            mode,
            search: s.c.scenario == "search-overload" && id & 1 == 0,
        });
        stop
    }
}
// A cancelled future still counts as a dispatched attempt.
struct Pending<'a> {
    worker: &'a Worker,
    at: u64,
    gap: u64,
    complete: bool,
}
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        if !self.complete {
            self.worker.attempts.lock().unwrap().push(Attempt {
                at: self.at,
                ms: self.worker.shared.now() - self.at,
                gap: self.gap,
                error: "Interrupted".into(),
                ..Default::default()
            });
        }
    }
}
struct AsyncDriver(Worker, Option<ReqwestTransport>);
impl AsyncTransport for AsyncDriver {
    fn now(&self) -> std::time::Instant {
        Instant::now().into_std()
    }
    async fn sleep(&self, d: Duration) {
        sleep(d).await
    }
    async fn send(&self, req: HttpRequest, t: &Timeouts, max: usize) -> Response {
        let s = &self.0.shared;
        let c = &s.c;
        let _permit = s.slots.acquire().await.unwrap();
        let mut gap = 0;
        if s.experiment() {
            let _turn = s.queue.lock().await;
            loop {
                let wait = s.gate.lock().unwrap().claim(c, s.now());
                if wait == 0 {
                    break;
                }
                sleep(Duration::from_millis(wait)).await;
            }
            gap = s.gate.lock().unwrap().gap;
        }
        let at = s.now();
        let mut pending = Pending {
            worker: &self.0,
            at,
            gap,
            complete: false,
        };
        let result = if let Some(inner) = &self.1 {
            inner.send(req, t, max).await
        } else {
            let r = s
                .world
                .lock()
                .unwrap()
                .respond(c, at, req.url.contains("query="));
            let d = Duration::from_millis(r.delay);
            sleep(d.min(t.total())).await;
            if s.experiment() {
                s.gate.lock().unwrap().observe(c, s.now(), &r)
            }
            if d >= t.total() {
                Err(TransportError::new(TransportErrorKind::Timeout, None))
            } else if r.status == 0 {
                Err(TransportError::new(TransportErrorKind::Io, None))
            } else {
                let mut h = Headers::new();
                if r.retry > 0 {
                    h.push("retry-after", r.retry.to_string())
                }
                if r.status == 503 {
                    h.push("x-ratelimit-zone", super::model::zone(c));
                }
                Ok(RawResponse::new(r.status, h, b"{}".to_vec()))
            }
        };
        pending.complete = true;
        self.0.record(at, gap, &result);
        result
    }
}
// The pipeline owns retry timing. The live harness only stops unsafe runs.
fn halt_live(scope: RateLimitScope, retry: Option<Duration>) -> bool {
    matches!(scope, RateLimitScope::Ip | RateLimitScope::UserAgent)
        || retry.is_some_and(|d| d > RetryPolicy::default().max_retry_after())
}

struct BlockingDriver(Worker, UreqTransport);
impl BlockingTransport for BlockingDriver {
    fn send(&self, req: HttpRequest, t: &Timeouts, max: usize) -> Response {
        let s = &self.0.shared;
        if s.live()
            && (s.now() >= s.c.duration_ms
                || s.sent.load(Ordering::Relaxed) >= s.c.requests
                || s.halt.load(Ordering::Relaxed))
        {
            return Err(TransportError::new(TransportErrorKind::Other, None));
        }
        let at = s.now();
        s.sent.fetch_add(1, Ordering::Relaxed);
        let r = self.1.send(req, t, max);
        if s.live() {
            if matches!(&r,Err(e) if e.kind()==TransportErrorKind::Tls)
                || matches!(&r,Ok(v) if matches!(v.status,401|403))
            {
                eprintln!("Safety stop: TLS or access denial");
                s.halt.store(true, Ordering::Relaxed);
            }
            eprintln!(
                "Live attempt {} at {} ms: status {}",
                s.sent.load(Ordering::Relaxed),
                at,
                r.as_ref().map_or(0, |v| v.status)
            );
        }
        self.0.record(at, 0, &r);
        r
    }
}
pub(super) async fn execute(c: Config) -> Result<Log> {
    let server = if c.mode == "local" {
        Some(Server::start(c.clone())?)
    } else {
        None
    };
    // Each paused runtime has its own time origin. Never reuse a host's queue.
    static RUN: AtomicUsize = AtomicUsize::new(0);
    let host = format!(
        "https://run-{}.invalid",
        RUN.fetch_add(1, Ordering::Relaxed)
    );
    let url = BaseUrl::parse(server.as_ref().map_or(host.as_str(), |v| &v.url))?;
    let s = Arc::new(Shared {
        start: Instant::now(),
        issued: AtomicUsize::new(0),
        sent: AtomicUsize::new(0),
        halt: Default::default(),
        log: Mutex::default(),
        world: Mutex::default(),
        gate: Mutex::default(),
        slots: Semaphore::new(c.in_flight),
        queue: Default::default(),
        c: c.clone(),
    });
    let throttle = if s.experiment() {
        Throttle::disabled()
    } else {
        Throttle::shared().with_interval(Duration::from_millis(c.interval_ms))
    };
    let mut jobs = tokio::task::JoinSet::new();
    for _ in 0..c.concurrency {
        let w = Worker {
            shared: s.clone(),
            attempts: Default::default(),
        };
        if c.transport == "ureq" {
            let mut b = ClientBuilder::blocking()
                .user_agent(project::user_agent())
                .transport(BlockingDriver(w.clone(), UreqTransport::new()))
                .throttle(throttle);
            if !s.live() {
                b = b.base_url(url.clone()).allow_insecure_http()
            } else {
                let state = s.clone();
                b = b.on_rate_limited(move |info| {
                    let halt = halt_live(info.scope, info.retry_after);
                    eprintln!(
                        "Live refusal: {:?}, retry_after={:?}, halt={halt}",
                        info.scope, info.retry_after
                    );
                    if halt {
                        state.halt.store(true, Ordering::Relaxed);
                    }
                });
            }
            let client = b.build()?;
            jobs.spawn_blocking(move || {
                while let Some((id, start, case)) = w.next() {
                    let remaining = w.shared.c.duration_ms - start;
                    let r = client
                        .with_deadline(Duration::from_millis(remaining.min(120000)))
                        .execute(&RawGet(&case));
                    if w.finish(id, start, Some(r), client.throttle_stats()) {
                        break;
                    }
                }
            });
        } else {
            let real = if server.is_some() {
                Some(ReqwestTransport::new()?)
            } else {
                None
            };
            let mut b = ClientBuilder::new_async()
                .user_agent(project::user_agent())
                .transport(AsyncDriver(w.clone(), real))
                .base_url(url.clone())
                .allow_insecure_http()
                .throttle(throttle);
            if c.transport == "virtual" {
                b = b.retry(RetryPolicy::default().with_backoff(Duration::ZERO, Duration::ZERO))
            }
            let client = b.build()?;
            jobs.spawn(async move {
                while let Some((id, start, case)) = w.next() {
                    let cfg = &w.shared.c;
                    let budget = Duration::from_millis((cfg.duration_ms - start).min(120000));
                    let cancel = cfg.scenario == "cancellation" && id & 1 == 0;
                    let limit = if cancel {
                        Duration::from_millis(10)
                    } else {
                        budget
                    };
                    let endpoint = RawGet(&case);
                    let scoped = client.with_deadline(budget);
                    let r = tokio::time::timeout(limit, async {
                        loop {
                            let response = scoped.execute(&endpoint).await;
                            // With the core limiter disabled, a refusal consumes
                            // the retry budget. Keep the same overall deadline
                            // as the production controller across these batches.
                            if !w.shared.experiment()
                                || !matches!(
                                    response,
                                    Err(Error::RateLimited {
                                        cause: RateLimitCause::Refused,
                                        ..
                                    })
                                )
                            {
                                break response;
                            }
                        }
                    })
                    .await
                    .ok();
                    if w.finish(id, start, r, client.throttle_stats()) {
                        break;
                    }
                }
            });
        }
    }
    while let Some(result) = jobs.join_next().await {
        result?
    }
    let mut log = std::mem::take(&mut *s.log.lock().unwrap());
    log.elapsed = s.now();
    // Terminal failures already end this worker in finish(). Only explicit
    // safety decisions cancel the remaining hourly windows.
    log.halt = s.halt.load(Ordering::Relaxed);
    Ok(log)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagnostics_extract_io_kind_without_sensitive_messages() {
        let io = std::io::Error::new(std::io::ErrorKind::ConnectionReset, "private payload");
        let err = TransportError::new(TransportErrorKind::Io, Some(Box::new(ureq::Error::Io(io))));
        assert_eq!(diagnostic(&err), "ConnectionReset");
    }
    #[test]
    fn live_refusals_respect_scope_and_longer_server_delays() {
        use RateLimitScope::*;
        for zone in [Global, Search, Unknown] {
            assert!(!halt_live(zone, Some(Duration::from_secs(1))));
            assert!(halt_live(zone, Some(Duration::from_secs(90))));
        }
        for zone in [Ip, UserAgent] {
            assert!(halt_live(zone, None));
        }
    }
}
