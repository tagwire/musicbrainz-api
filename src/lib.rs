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
//! - **Reliable rate limiting** (ADR-014): one limiter per host shared by
//!   the whole process, 1 request / 1.1 s, no burst, retries go through it,
//!   and it slows down automatically on `503` responses.
//! - **I/O-free core**: request building, retries, rate limiting and parsing
//!   are pure code; transports only send, receive and sleep.
//! - **Types that prevent mistakes**: `Mbid<Artist>` is not an
//!   `Mbid<Release>`, includes are typed per entity, a client cannot be built
//!   without a User-Agent.
//! - **Tolerant models**: an unknown value never fails a response.
//!
//! ```no_run
//! # #[cfg(feature = "ureq")]
//! # fn main() -> Result<(), musicbrainz_api::Error> {
//! use musicbrainz_api::prelude::*;
//!
//! let client = BlockingClient::builder()
//!     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
//!     .build()?;
//! let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
//! let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send()?;
//! assert_eq!(artist.name, "Nirvana");
//! # Ok(())
//! # }
//! # #[cfg(not(feature = "ureq"))]
//! # fn main() {}
//! ```
//!
//! # Features
//!
//! | Feature | Default | Effect |
//! |---|:-:|---|
//! | `blocking` | ✅ | [`BlockingClient`] and the blocking transport trait |
//! | `ureq` | ✅ | Blocking transport based on `ureq` (rustls) |
//! | `async` | | Async [`Client`] and the `AsyncTransport` trait, without implementation |
//! | `reqwest` | | Async transport based on `reqwest` (rustls); requires tokio |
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

pub use client::{Async, Blocking, ClientBuilder, DefaultTransport, HasUserAgent, NoUserAgent};
#[cfg(feature = "blocking")]
pub use client::{BlockingClient, Items, Pages};
#[cfg(feature = "async")]
pub use client::{Client, ItemStream, PageStream};
pub use error::{Error, RateLimitCause};

/// Compiles the README examples (they need every transport).
#[cfg(all(doctest, feature = "ureq", feature = "reqwest"))]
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
