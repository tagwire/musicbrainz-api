//! Client for the [MusicBrainz](https://musicbrainz.org) web
//! service (WS/2).
//!
//! **Status: 0.x, heading for 1.0.** Lookup, browse and search of every
//! MusicBrainz entity, collections, OAuth2 tokens and submissions. The
//! [`guide`] has recipes (an artist's whole catalogue, tagging from a disc
//! ID, rate limiting in a multi-threaded service); the
//! [README](https://github.com/tagwire/musicbrainz-api#examples) has more
//! examples: browse with automatic pagination, search, async, errors.
//!
//! - **Reliable rate limiting**: one limiter per host shared by
//!   the whole process, 1 request / 1.1 s, no burst, retries go through it,
//!   and it slows down automatically on `503` responses.
//! - **I/O-free core**: request building, retries, rate limiting and parsing
//!   are pure code; transports only send, receive and sleep. They live in
//!   their own crates: `musicbrainz-api-ureq` (blocking) and
//!   `musicbrainz-api-reqwest` (async, tokio), or any HTTP client through
//!   the [`transport`] traits.
//! - **Types that prevent mistakes**: `Mbid<Artist>` is not an
//!   `Mbid<Release>`, includes are typed per entity, a client cannot be built
//!   without a User-Agent.
//! - **Tolerant models**: an unknown value never fails a response.
//!
//! ```no_run
//! # fn main() -> Result<(), musicbrainz_api::Error> {
//! use musicbrainz_api::prelude::*;
//!
//! let client = musicbrainz_api_ureq::builder()
//!     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
//!     .build()?;
//! let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
//! let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send()?;
//! assert_eq!(artist.name, "Nirvana");
//! # Ok(())
//! # }
//! ```
//!
//! # Features
//!
//! | Feature | Default | Effect |
//! |---|:-:|---|
//! | `blocking` | ✅ | [`BlockingClient`] and the blocking transport trait (transport: `musicbrainz-api-ureq`) |
//! | `async` | | Async [`Client`] and the `AsyncTransport` trait (transport: `musicbrainz-api-reqwest`) |
//! | `tracing` | | Rate-limiter events under the `musicbrainz_api::throttle` target (see the README); never tokens nor bodies |
//! | `cross-process` | | Rate shared between the processes of a machine (locked file) |
//! | `submit` | | Submissions: tags, ratings, barcodes, ISRCs, collection contents |
//! | `oauth` | | Access tokens renewed with their refresh token (`auth::RefreshingToken`) |
//! | `jiff_1` | | Conversion from [`model::Timestamp`] to `jiff::Timestamp` |
#![forbid(unsafe_code)]
#![cfg_attr(
    not(any(feature = "blocking", feature = "async")),
    allow(
        dead_code,
        unused_imports,
        reason = "without a client feature, only the pure core is compiled"
    )
)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod auth;
mod client;
pub mod config;
pub mod endpoint;
mod error;
pub mod guide;
pub mod ids;
pub mod model;
mod pipeline;
pub mod query;
#[cfg(feature = "submit")]
pub mod submit;
mod throttle;
pub mod transport;

pub use client::{Async, Blocking, ClientBuilder, HasUserAgent, NoTransport, NoUserAgent};
#[cfg(feature = "blocking")]
pub use client::{BlockingClient, Items, Pages};
#[cfg(feature = "async")]
pub use client::{Client, ItemStream, PageStream};
pub use error::{Error, InputKind, RateLimitCause};

/// Compiles the README examples (they need every transport).
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

/// Internal parsers exposed to the fuzz targets only (`cargo fuzz` sets
/// `cfg(fuzzing)`); not part of the API.
#[cfg(fuzzing)]
#[doc(hidden)]
pub mod __fuzz {
    use std::time::{Duration, SystemTime};

    /// See `pipeline::retry::parse_retry_after`.
    #[must_use]
    pub fn parse_retry_after(value: &str, wall: SystemTime) -> Option<Duration> {
        crate::pipeline::retry::parse_retry_after(value, wall)
    }

    /// See `RateLimitScope::from_headers`.
    #[must_use]
    pub fn rate_limit_scope(
        headers: &crate::transport::Headers,
    ) -> (crate::config::RateLimitScope, Option<String>) {
        (
            crate::config::RateLimitScope::from_headers(headers),
            crate::config::RateLimitScope::raw_zone(headers).map(str::to_owned),
        )
    }

    /// See `query::search::quote`.
    #[must_use]
    pub fn lucene_quote(value: &str) -> String {
        crate::query::search::quote(value)
    }

    /// One answer of the scripted transport of [`drive_call`].
    #[derive(Debug)]
    pub enum Answer {
        /// A response, after `latency`.
        Response {
            status: u16,
            headers: crate::transport::Headers,
            latency: Duration,
        },
        /// A transport failure, after `latency`.
        Failure {
            kind: crate::transport::TransportErrorKind,
            latency: Duration,
        },
    }

    /// The settings of a call driven by [`drive_call`].
    #[derive(Debug)]
    pub struct CallPlan {
        /// `POST` (not idempotent) rather than `GET`.
        pub post: bool,
        /// Deadline of the call.
        pub deadline: Duration,
        /// Attempts of the retry policy.
        pub max_attempts: u32,
        /// Seed of the backoff jitter.
        pub seed: u64,
    }

    /// What happened during a call driven by [`drive_call`].
    #[derive(Debug)]
    pub struct CallTrace {
        /// When each request was sent, from the start of the call.
        pub sends: Vec<Duration>,
        /// When the call finished, from its start.
        pub elapsed: Duration,
        /// The limiter's base spacing between two requests.
        pub base_interval: Duration,
        /// Reservations still queued in the limiter once the call is over.
        pub queued_after: usize,
    }

    /// Drives a call with an isolated limiter against a scripted transport,
    /// on a simulated clock. A sleep lasts exactly what it asks; a send
    /// lasts the answer's latency, or the attempt's timeout when that is
    /// shorter (the answer then becomes a timeout). Once the script is
    /// over, every request gets a `200`. `None` if the call has not
    /// finished after `max_steps` steps.
    #[must_use]
    pub fn drive_call(
        plan: &CallPlan,
        answers: Vec<Answer>,
        max_steps: usize,
    ) -> Option<CallTrace> {
        use crate::config::{Settings, Throttle};
        use crate::pipeline::{Call, Clock, Event, RetryPolicy, Shared, Step};
        use crate::transport::{
            Headers, HttpRequest, Method, RawResponse, TransportError, TransportErrorKind,
        };
        use std::sync::Arc;
        use std::time::Instant;

        let settings = Settings {
            throttle: Throttle::isolated(),
            retry: RetryPolicy::default().with_max_attempts(plan.max_attempts),
            deadline: plan.deadline,
            ..Settings::default()
        };
        let base_interval = settings.throttle.interval;
        let shared = Arc::new(Shared::new(settings));
        let method = if plan.post { Method::Post } else { Method::Get };
        let request = HttpRequest::new(method, "https://musicbrainz.org/ws/2/artist/x?fmt=json");
        let start = Instant::now();
        let mut call = Call::new(Arc::clone(&shared), request, None, start, plan.deadline)
            .with_seed(plan.seed);
        let mut answers = answers.into_iter();
        let mut elapsed = Duration::ZERO;
        let mut sends = Vec::new();
        let mut event = Event::Ready;
        for _ in 0..max_steps {
            let clock = Clock {
                mono: start.checked_add(elapsed)?,
                wall: SystemTime::UNIX_EPOCH.checked_add(elapsed)?,
            };
            match call.advance(event, clock) {
                Step::Wait(d) => {
                    elapsed = elapsed.checked_add(d)?;
                    event = Event::Ready;
                }
                Step::Send(_, timeouts) => {
                    sends.push(elapsed);
                    let limit = timeouts.total();
                    let (latency, answer) = match answers.next() {
                        Some(Answer::Response {
                            status,
                            headers,
                            latency,
                        }) => (
                            latency,
                            Event::Response(RawResponse::new(status, headers, Vec::new())),
                        ),
                        Some(Answer::Failure { kind, latency }) => (
                            latency,
                            Event::TransportError(TransportError::new(kind, None)),
                        ),
                        None => (
                            Duration::ZERO,
                            Event::Response(RawResponse::new(200, Headers::new(), Vec::new())),
                        ),
                    };
                    if latency > limit {
                        elapsed = elapsed.checked_add(limit)?;
                        event = Event::TransportError(TransportError::new(
                            TransportErrorKind::Timeout,
                            None,
                        ));
                    } else {
                        elapsed = elapsed.checked_add(latency)?;
                        event = answer;
                    }
                }
                Step::Done(_) => {
                    let queued_after = shared.limiter.as_ref().map_or(0, |l| l.stats().queued);
                    return Some(CallTrace {
                        sends,
                        elapsed,
                        base_interval,
                        queued_after,
                    });
                }
            }
        }
        None
    }
}

/// Everything needed for everyday use.
pub mod prelude {
    #[cfg(feature = "blocking")]
    pub use crate::BlockingClient;
    #[cfg(feature = "async")]
    pub use crate::Client;
    pub use crate::config::{
        BaseUrl, Contact, RateLimitScope, RetryPolicy, SecretString, Throttle, Timeouts, UserAgent,
    };
    pub use crate::ids::{AnyMbid, Isrc, Iswc, Mbid};
    pub use crate::model::{Area, Artist, PartialDate};
    pub use crate::query::{
        ArtistInc, ArtistQuery, LabelQuery, Limit, RecordingQuery, Rel, ReleaseGroupQuery,
        ReleaseQuery, SearchQuery,
    };
    pub use crate::{Error, RateLimitCause};
}
