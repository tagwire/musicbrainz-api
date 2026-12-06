//! Typestate builder: a client cannot be built without a User-Agent.

use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{
    BaseUrl, RateLimitInfo, RetryPolicy, SecretString, Settings, Throttle, Timeouts, UserAgent,
};

/// Builder state: no User-Agent yet, `build()` is not available.
#[derive(Debug)]
pub enum NoUserAgent {}
/// Builder state: User-Agent set, `build()` is available.
#[derive(Debug)]
pub enum HasUserAgent {}
/// Builder state: no transport yet, `build()` is not available. Give one
/// with [`ClientBuilder::transport`], or start from a transport crate's
/// `builder()` (`musicbrainz-api-ureq`, `musicbrainz-api-reqwest`).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTransport;
/// Marker: builds a [`BlockingClient`](crate::BlockingClient).
#[derive(Debug)]
pub enum Blocking {}
/// Marker: builds an async [`Client`](crate::Client).
#[derive(Debug)]
pub enum Async {}

/// Client builder. Obtained from a transport crate
/// (`musicbrainz_api_ureq::builder()`, `musicbrainz_api_reqwest::builder()`),
/// or with [`ClientBuilder::blocking`] or [`ClientBuilder::new_async`] and
/// [`transport`](Self::transport). `build()` needs a User-Agent and a
/// transport.
#[derive(Debug)]
#[must_use]
pub struct ClientBuilder<K, T = NoTransport, U = NoUserAgent> {
    pub(crate) settings: Settings,
    pub(crate) transport: T,
    marker: PhantomData<fn() -> (K, U)>,
}

impl ClientBuilder<Blocking> {
    /// Builder of a blocking client, for any
    /// [`BlockingTransport`](crate::transport::BlockingTransport): give it
    /// with [`transport`](Self::transport).
    pub fn blocking() -> Self {
        Self::empty()
    }
}

impl ClientBuilder<Async> {
    /// Builder of an async client, for any
    /// [`AsyncTransport`](crate::transport::AsyncTransport): give it with
    /// [`transport`](Self::transport).
    ///
    /// ```no_run
    /// # #[cfg(feature = "async")]
    /// # fn demo<T: musicbrainz_api::transport::AsyncTransport>(
    /// #     my_transport: T,
    /// # ) -> Result<musicbrainz_api::Client<T>, musicbrainz_api::Error> {
    /// use musicbrainz_api::ClientBuilder;
    /// use musicbrainz_api::prelude::*;
    ///
    /// let client = ClientBuilder::new_async()
    ///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    ///     .transport(my_transport)
    ///     .build()?;
    /// # Ok(client)
    /// # }
    /// ```
    pub fn new_async() -> Self {
        Self::empty()
    }
}

impl<K> ClientBuilder<K> {
    pub(crate) fn empty() -> Self {
        Self {
            settings: Settings::default(),
            transport: NoTransport,
            marker: PhantomData,
        }
    }
}

impl<K, T, U> ClientBuilder<K, T, U> {
    /// User-Agent identifying the application (mandatory).
    pub fn user_agent(self, user_agent: UserAgent) -> ClientBuilder<K, T, HasUserAgent> {
        let mut settings = self.settings;
        settings.user_agent = Some(user_agent);
        ClientBuilder {
            settings,
            transport: self.transport,
            marker: PhantomData,
        }
    }

    /// Custom transport.
    pub fn transport<T2>(self, transport: T2) -> ClientBuilder<K, T2, U> {
        ClientBuilder {
            settings: self.settings,
            transport,
            marker: PhantomData,
        }
    }

    /// Server root. Default `https://musicbrainz.org`.
    pub fn base_url(mut self, base_url: BaseUrl) -> Self {
        self.settings.base_url = base_url;
        self
    }

    /// Allows a plain-HTTP base URL (local mirror). Credentials are still
    /// never sent over plain HTTP.
    pub fn allow_insecure_http(mut self) -> Self {
        self.settings.allow_insecure_http = true;
        self
    }

    /// A fixed OAuth2 bearer token, sent only to requests that need it.
    ///
    /// Replaces any [`token_source`](Self::token_source).
    pub fn oauth_token(mut self, token: SecretString) -> Self {
        self.settings.auth = Some(crate::auth::Auth::fixed(token));
        self
    }

    /// Where the OAuth2 bearer token comes from, asked before each request
    /// that needs it (see [`TokenSource`](crate::auth::TokenSource)).
    ///
    /// Replaces any [`oauth_token`](Self::oauth_token).
    pub fn token_source(mut self, source: impl crate::auth::TokenSource) -> Self {
        self.settings.auth = Some(crate::auth::Auth::from_source(Arc::new(source)));
        self
    }

    /// An OAuth2 token renewed by the client itself, with the refresh
    /// token, shortly before it expires and after a `401` (see
    /// [`RefreshingToken`](crate::auth::RefreshingToken)).
    ///
    /// Replaces any [`oauth_token`](Self::oauth_token) or
    /// [`token_source`](Self::token_source). `build()` fails when the token
    /// endpoint cannot be derived from the server (see
    /// [`RefreshingToken::token_url`](crate::auth::RefreshingToken::token_url)).
    #[cfg(feature = "oauth")]
    pub fn refreshing_token(mut self, token: crate::auth::RefreshingToken) -> Self {
        self.settings.auth = Some(crate::auth::Auth::refreshing(token));
        self
    }

    /// Connection and per-attempt timeouts.
    pub fn timeouts(mut self, timeouts: Timeouts) -> Self {
        self.settings.timeouts = timeouts;
        self
    }

    /// Maximum response body size. Default 32 MiB.
    pub fn max_body(mut self, bytes: usize) -> Self {
        self.settings.max_body = bytes;
        self
    }

    /// Rate limiter settings. Default [`Throttle::shared()`].
    pub fn throttle(mut self, throttle: Throttle) -> Self {
        self.settings.throttle = throttle;
        self
    }

    /// Explicit opt-in to disable or loosen rate limiting on
    /// musicbrainz.org, or to give a client its own limiter outside the
    /// process-wide one ([`Throttle::isolated`]). Only with the operators'
    /// permission: an IP ban affects the whole machine.
    pub fn i_have_permission_to_exceed_rate_limit(mut self) -> Self {
        self.settings.rate_limit_opt_in = true;
        self
    }

    /// Shares the rate limit with the other processes of the machine:
    /// a locked file per host in `$XDG_RUNTIME_DIR` or
    /// the user's cache directory. Use it when several programs or
    /// processes query MusicBrainz from the same machine.
    ///
    /// Waiting for the lock never blocks the thread: while another process
    /// holds it, the request waits a few milliseconds like for any slot (an
    /// async client yields to its runtime). If the file cannot be used, or
    /// stays locked for more than half a second, the client falls back to
    /// this process only, with a `tracing` warning, and tries the file again
    /// a minute later: never an error.
    ///
    /// The file is opened, read and written with synchronous calls, an
    /// async client included. On a local file system they take a few
    /// microseconds; on a slow or network file system they would hold up
    /// the runtime's thread, so keep the file on a local disk.
    ///
    /// The rate limiter belongs to the host, not to the client: the first
    /// client of a host that coordinates chooses the file. A later client of
    /// the same host that asks for another directory uses that same file,
    /// with a `tracing` warning.
    #[cfg(feature = "cross-process")]
    pub fn coordinate_across_processes(mut self) -> Self {
        self.settings.coordination = crate::config::Coordination::DefaultDir;
        self
    }

    /// Same as [`coordinate_across_processes`](Self::coordinate_across_processes),
    /// with the slot files in `dir` (e.g. a volume shared by containers).
    /// Use a local file system: locks are unreliable over network shares.
    ///
    /// Prefer a directory only the processes' users can write to. On Unix,
    /// a missing directory is created `0700` and the file `0600`; a
    /// symbolic link, anything but a regular file, or a file every user
    /// may write to, in place of the slot file is refused (coordination
    /// then falls back to this process). Others able to write to the file
    /// (its owner, or its group) can still slow the processes down (by up
    /// to 10 minutes per request).
    #[cfg(feature = "cross-process")]
    pub fn coordinate_across_processes_in(mut self, dir: impl Into<std::path::PathBuf>) -> Self {
        self.settings.coordination = crate::config::Coordination::Dir(dir.into());
        self
    }

    /// Called after each rate-limit response (e.g. to show "slowing down").
    pub fn on_rate_limited(mut self, f: impl Fn(&RateLimitInfo) + Send + Sync + 'static) -> Self {
        self.settings.on_rate_limited = Some(Arc::new(f));
        self
    }

    /// Retry policy.
    pub fn retry(mut self, retry: RetryPolicy) -> Self {
        self.settings.retry = retry;
        self
    }

    /// Longest duration of a request, waiting for the limiter and retries
    /// included. Default 120 s.
    ///
    /// One exception: a token renewal (`oauth`) started before the deadline
    /// runs to its end, within [`Timeouts::total`]: cutting it short could
    /// lose a refresh token the server has already rotated. The request
    /// then fails if the deadline has passed, with the renewed tokens kept.
    pub fn deadline(mut self, deadline: Duration) -> Self {
        self.settings.deadline = deadline;
        self
    }
}
