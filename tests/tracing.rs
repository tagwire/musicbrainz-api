//! Events of the rate limiter (`tracing`), as an application receives them.
//!
//! In their own process: `tracing` caches whether anyone listens to an event
//! when a thread first reaches it, so tests without a subscriber, running in
//! parallel, could silence the events for good. Here the subscriber is
//! installed before any event, for the whole process.
#![cfg(all(feature = "async", feature = "tracing"))]
#![allow(clippy::unwrap_used, reason = "tests")]

mod common;

use std::cell::RefCell;
use std::fmt::Write as _;
use std::future::Future;
use std::sync::{Mutex, Once};
use std::time::Duration;

use common::ARTIST_JSON;
use musicbrainz_api::config::{Throttle, Timeouts};
use musicbrainz_api::prelude::*;
use musicbrainz_api::transport::{
    AsyncTransport, Headers, HttpRequest, RawResponse, TransportError,
};
use tracing::field::{Field, Visit};
use tracing::span;

thread_local! {
    /// Each test runs on its own thread, on a single-threaded runtime.
    static LINES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// Collects the throttle events above `debug`, one line each:
/// `LEVEL message field=value ...`.
struct Collector;

impl tracing::Subscriber for Collector {
    fn enabled(&self, meta: &tracing::Metadata<'_>) -> bool {
        meta.target() == "musicbrainz_api::throttle" && *meta.level() <= tracing::Level::INFO
    }

    fn event(&self, event: &tracing::Event<'_>) {
        #[derive(Default)]
        struct Line {
            message: String,
            fields: String,
        }
        impl Visit for Line {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.message = format!("{value:?}");
                } else {
                    write!(self.fields, " {}={value:?}", field.name()).unwrap();
                }
            }
        }
        let mut line = Line::default();
        event.record(&mut line);
        let level = event.metadata().level();
        let text = format!("{level} {}{}", line.message, line.fields);
        LINES.with_borrow_mut(|lines| lines.push(text));
    }

    fn new_span(&self, _: &span::Attributes<'_>) -> span::Id {
        span::Id::from_u64(1)
    }
    fn record(&self, _: &span::Id, _: &span::Record<'_>) {}
    fn record_follows_from(&self, _: &span::Id, _: &span::Id) {}
    fn enter(&self, _: &span::Id) {}
    fn exit(&self, _: &span::Id) {}
}

type Refusal = &'static [(&'static str, &'static str)];

/// Answers `503` with the scripted headers, or an artist for `None`, on
/// tokio's paused clock.
struct Scripted(Mutex<std::vec::IntoIter<Option<Refusal>>>);

impl AsyncTransport for Scripted {
    fn send(
        &self,
        _: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> impl Future<Output = Result<RawResponse, TransportError>> + Send {
        let reply = self.0.lock().unwrap().next().unwrap();
        std::future::ready(Ok(match reply {
            Some(headers) => RawResponse::new(503, headers.iter().copied().collect(), Vec::new()),
            None => RawResponse::new(200, Headers::new(), ARTIST_JSON.into()),
        }))
    }

    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(d)
    }

    fn now(&self) -> std::time::Instant {
        tokio::time::Instant::now().into_std()
    }
}

/// Makes `calls` lookups, a minute apart, and returns their events.
async fn events(interval: u64, calls: usize, script: Vec<Option<Refusal>>) -> Vec<String> {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| tracing::subscriber::set_global_default(Collector).unwrap());
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .transport(Scripted(Mutex::new(script.into_iter())))
        // Isolated from the other test: needs the opt-in on musicbrainz.org.
        .throttle(Throttle::isolated().with_interval(Duration::from_secs(interval)))
        .i_have_permission_to_exceed_rate_limit()
        .build()
        .unwrap();
    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    for _ in 0..calls {
        assert_eq!(client.lookup(id).send().await.unwrap().name, "Nirvana");
        tokio::time::advance(Duration::from_secs(60)).await;
    }
    LINES.take()
}

/// A busy server pauses the host without widening the interval: the events
/// say so, and a summary counts the refusals.
#[tokio::test(start_paused = true)]
async fn global_refusals_are_pauses_then_summarised() {
    const BUSY: Option<Refusal> = Some(&[("Retry-After", "1"), ("X-RateLimit-Zone", "global")]);
    let lines = events(3, 3, vec![BUSY, None, BUSY, None, BUSY, None]).await;
    let paused = "WARN throttle.paused scope=Global zone=\"global\" \
                  retry_after_ms=1000 pause_ms=3000";
    // Refused at 0, 63 and 126 s; the last one starts the next window.
    let summary = "INFO throttle.summary refused=2 retried=2 window_s=126";
    assert_eq!(lines, [paused, paused, paused, summary]);
}

#[tokio::test(start_paused = true)]
async fn a_widened_interval_comes_with_its_cause() {
    const IP: Option<Refusal> = Some(&[("Retry-After", "2"), ("X-RateLimit-Zone", "ip")]);
    let lines = events(2, 1, vec![IP, Some(&[]), Some(&[]), None]).await;
    assert_eq!(
        lines,
        [
            "WARN throttle.slowdown scope=Ip zone=\"ip\" retry_after_ms=2000 \
             previous_interval_ms=2000 interval_ms=4000",
            "WARN throttle.slowdown scope=Unknown zone=\"\" \
             previous_interval_ms=4000 interval_ms=8000",
            "WARN throttle.paused scope=Unknown zone=\"\" pause_ms=8000",
        ]
    );
}
