//! Client configuration.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

mod base_url;
mod user_agent;

pub use base_url::BaseUrl;
pub use user_agent::{Contact, UserAgent};

pub use crate::pipeline::RetryPolicy;
pub use crate::throttle::{ThrottleMode, ThrottleStats};

/// The configuration is invalid, or does not allow a request.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ConfigError {
    /// See [`UserAgent::new`].
    #[error("invalid User-Agent: {reason}")]
    InvalidUserAgent {
        /// Why.
        reason: String,
    },
    /// See [`BaseUrl::parse`].
    #[error("invalid base URL: {reason}")]
    InvalidBaseUrl {
        /// Why.
        reason: String,
    },
    /// A plain-HTTP base URL needs `allow_insecure_http()`.
    #[error("plain HTTP base URL without `allow_insecure_http()`")]
    InsecureHttp,
    /// Credentials are never sent over plain HTTP.
    #[error("an OAuth token cannot be used over plain HTTP")]
    InsecureAuthentication,
    /// Disabling, loosening or isolating the rate limiter on musicbrainz.org
    /// needs an explicit opt-in.
    #[error(
        "rate limiting below 1 request per second, or outside the process-wide \
         limiter, on musicbrainz.org requires `i_have_permission_to_exceed_rate_limit()`"
    )]
    RateLimitOptInRequired,
    /// The request needs authentication but no token is configured.
    #[error("this request requires an OAuth token")]
    MissingToken,
    /// The token endpoint of a refreshing token cannot be derived from
    /// the server (any server but musicbrainz.org and its sub-domains):
    /// give it with `RefreshingToken::token_url`.
    #[error(
        "the OAuth token endpoint for `{host}` is unknown: set it with `RefreshingToken::token_url`"
    )]
    TokenUrlRequired {
        /// Host of the configured server.
        host: String,
    },
    /// Another invalid setting.
    #[error("invalid setting: {reason}")]
    InvalidSetting {
        /// Why.
        reason: String,
    },
}

/// Connection and per-attempt timeouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    connect: Duration,
    total: Duration,
}

impl Timeouts {
    /// Sets the timeout to establish a connection (TLS included).
    /// Default 10 s. Must be positive: `build()` refuses zero.
    #[must_use]
    pub const fn with_connect(mut self, d: Duration) -> Self {
        self.connect = d;
        self
    }

    /// Sets the timeout of one attempt, body included. Default 30 s.
    /// Must be positive: `build()` refuses zero.
    #[must_use]
    pub const fn with_total(mut self, d: Duration) -> Self {
        self.total = d;
        self
    }

    /// Timeout to establish a connection.
    #[must_use]
    pub const fn connect(&self) -> Duration {
        self.connect
    }

    /// Timeout of one attempt.
    #[must_use]
    pub const fn total(&self) -> Duration {
        self.total
    }
}

impl Default for Timeouts {
    fn default() -> Self {
        Self {
            connect: Duration::from_secs(10),
            total: Duration::from_secs(30),
        }
    }
}

/// A secret string (OAuth token), redacted in `Debug`.
///
/// Two secrets compare in time independent of their contents (only their
/// lengths can be told apart), and the bytes are overwritten with zeros
/// when the value is dropped. That second guarantee is best effort: copies
/// made elsewhere (the `Authorization` header of a request, a body, a
/// `String` the application kept) are not erased.
#[derive(Clone)]
pub struct SecretString(String);

impl PartialEq for SecretString {
    fn eq(&self, other: &Self) -> bool {
        let (a, b) = (self.0.as_bytes(), other.0.as_bytes());
        if a.len() != b.len() {
            return false;
        }
        // Every byte is read whatever the differences: no early exit
        // telling how many leading bytes matched.
        let diff = a.iter().zip(b).fold(0_u8, |acc, (x, y)| acc | (x ^ y));
        std::hint::black_box(diff) == 0
    }
}

impl Eq for SecretString {}

impl Drop for SecretString {
    fn drop(&mut self) {
        // `into_bytes` keeps the allocation: the zeros overwrite the secret
        // itself, and `black_box` keeps the writes from being optimised
        // away before the memory is freed.
        let mut bytes = std::mem::take(&mut self.0).into_bytes();
        bytes.fill(0);
        std::hint::black_box(&bytes);
    }
}

impl SecretString {
    /// Wraps a secret.
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }

    /// The secret itself.
    #[must_use]
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl From<String> for SecretString {
    fn from(s: String) -> Self {
        Self(s)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<redacted>\"")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ThrottleScope {
    Shared,
    Isolated,
    Disabled,
}

/// Rate limiter settings.
///
/// The limiter belongs to the **process**, not to the client: every client
/// of a host shares it by default, whether blocking or async. A rate-limit
/// response received by one of them slows all the others down.
/// `musicbrainz.org` and `beta.musicbrainz.org` count as one host: the
/// operators limit the rate per IP address, so both share one limiter.
///
/// # Behaviour
///
/// - One request every 1.1 s, no burst; retries go through the limiter.
/// - Each `503` doubles the interval, up to 8 s. It is halved back towards
///   1.1 s after 10 consecutive successes, or by a success 15 s after the
///   last `503` or the last step, whichever comes first: about 45 s from
///   8 s back to 1.1 s.
/// - **Saturation**: 3 consecutive `503` at 8 s mean the refusals
///   do not come from this process. The limiter then lets only one *probe*
///   request through every 30 s (then 60 s, 120 s… up to 5 min) until one
///   succeeds. Requests that cannot get a slot before their deadline fail
///   at once with [`Error::RateLimited`](crate::Error::RateLimited)
///   `{ saturated: true, .. }`.
///
/// # If you keep receiving 503
///
/// Look at the [`RateLimitScope`] of the error first.
/// [`RateLimitScope::Global`] means the MusicBrainz server is busy for every
/// client: nothing to do but wait. Otherwise, MusicBrainz limits each
/// **IP address** to about one request per second, shared by everything
/// behind it. Check, in that order:
/// - other software on the same network querying MusicBrainz (Picard,
///   beets, Lidarr, media servers and their plugins…);
/// - several processes of your own on the machine: enable the
///   `cross-process` feature so that they share one budget;
/// - an IPv4 address shared by your Internet provider with other
///   subscribers;
/// - a User-Agent limit ([`RateLimitScope::UserAgent`]): use your own
///   application name in the [`UserAgent`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Throttle {
    pub(crate) scope: ThrottleScope,
    pub(crate) interval: Duration,
}

impl Throttle {
    /// Default: the process-wide limiter of the host, one request per 1.1 s.
    #[must_use]
    pub const fn shared() -> Self {
        Self {
            scope: ThrottleScope::Shared,
            interval: Duration::from_millis(1100),
        }
    }

    /// A limiter owned by this client only, outside the process-wide
    /// registry (tests). Several such clients add up their rates, so on
    /// musicbrainz.org it requires
    /// [`i_have_permission_to_exceed_rate_limit`](crate::ClientBuilder::i_have_permission_to_exceed_rate_limit).
    #[must_use]
    pub const fn isolated() -> Self {
        Self {
            scope: ThrottleScope::Isolated,
            interval: Duration::from_millis(1100),
        }
    }

    /// No rate limiting at all (local mirror). Refused for musicbrainz.org
    /// without `i_have_permission_to_exceed_rate_limit()`: an IP ban affects
    /// the whole machine.
    #[must_use]
    pub const fn disabled() -> Self {
        Self {
            scope: ThrottleScope::Disabled,
            interval: Duration::ZERO,
        }
    }

    /// Sets the nominal interval between two requests. Default 1.1 s.
    ///
    /// A shared limiter applies the most conservative interval among the
    /// clients of its host that are still alive: one client cannot loosen
    /// what another asked. A client's interval stops applying once the
    /// client, its clones and its in-flight requests are gone. To change the
    /// interval while the process runs, build a new client and drop the old
    /// one.
    ///
    /// With `ClientBuilder::coordinate_across_processes()` (`cross-process`
    /// feature), an interval above 10 minutes is not shared with the other processes
    /// (a slot that far ahead is taken for a clock jump).
    ///
    /// On `musicbrainz.org`, an interval below 1 s requires
    /// [`i_have_permission_to_exceed_rate_limit`](crate::ClientBuilder::i_have_permission_to_exceed_rate_limit).
    #[must_use]
    pub const fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    /// The nominal interval between two requests (zero when disabled).
    #[must_use]
    pub const fn interval(&self) -> Duration {
        self.interval
    }
}

impl Default for Throttle {
    fn default() -> Self {
        Self::shared()
    }
}

/// Which limit a rate-limit response (`503`) comes from, read from the
/// `X-RateLimit-Zone` header.
///
/// MusicBrainz enforces several limits. Only [`Ip`](Self::Ip) depends on the
/// traffic of this machine and its network; [`Global`](Self::Global) means
/// the whole server is busy, and [`Search`](Self::Search) the search
/// server, for every client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum RateLimitScope {
    /// The server-wide limit: MusicBrainz is busy for everybody.
    Global,
    /// The limit of the search server (`X-RateLimit-Zone: search`): searches
    /// are refused for everybody, lookups and browses may still pass.
    Search,
    /// The limit of the client's IP address (about one request per second).
    Ip,
    /// A limit on the User-Agent.
    UserAgent,
    /// No or unrecognised zone header.
    #[default]
    Unknown,
}

impl RateLimitScope {
    /// Raw zone header: `X-RateLimit-Zone`, else `X-RateLimit-Who`.
    pub(crate) fn raw_zone(headers: &crate::transport::Headers) -> Option<&str> {
        headers
            .get("x-ratelimit-zone")
            .or_else(|| headers.get("x-ratelimit-who"))
    }

    /// From the `X-RateLimit-Zone` header, else `X-RateLimit-Who`.
    pub(crate) fn from_headers(headers: &crate::transport::Headers) -> Self {
        let Some(value) = Self::raw_zone(headers) else {
            return Self::Unknown;
        };
        let value = value.trim().to_ascii_lowercase();
        if value == "global" {
            Self::Global
        } else if value == "search" {
            Self::Search
        } else if value == "ip" || value.starts_with("ip=") || value.starts_with("ip:") {
            Self::Ip
        } else if value == "ua" || value.starts_with("ua=") || value.contains("user-agent") {
            Self::UserAgent
        } else {
            Self::Unknown
        }
    }
}

/// Passed to the `on_rate_limited` callback after a rate-limit response.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RateLimitInfo {
    /// Host that answered.
    pub host: String,
    /// `Retry-After` sent by the server, if any.
    pub retry_after: Option<Duration>,
    /// New spacing of the shared limiter (the probe spacing when saturated).
    pub new_interval: Duration,
    /// The limiter is saturated: refusals persist at the slowest rate, so
    /// their cause is external.
    pub saturated: bool,
    /// Which limit refused the request.
    pub scope: RateLimitScope,
    /// Raw `X-RateLimit-Zone` value (else `X-RateLimit-Who`), for
    /// diagnostics: it explains an [`RateLimitScope::Unknown`] scope.
    pub zone: Option<String>,
}

pub(crate) type RateLimitCallback = Arc<dyn Fn(&RateLimitInfo) + Send + Sync>;

/// Machine-wide coordination of the rate limiter.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum Coordination {
    /// This process only (default).
    #[default]
    Off,
    /// Slot files in the default runtime or cache directory.
    #[cfg_attr(
        not(feature = "cross-process"),
        allow(dead_code, reason = "feature-gated")
    )]
    DefaultDir,
    /// Slot files in this directory.
    #[cfg_attr(
        not(feature = "cross-process"),
        allow(dead_code, reason = "feature-gated")
    )]
    Dir(std::path::PathBuf),
}

/// Everything a client needs, validated once at build time.
#[derive(Clone)]
pub(crate) struct Settings {
    pub(crate) user_agent: Option<UserAgent>,
    pub(crate) base_url: BaseUrl,
    pub(crate) allow_insecure_http: bool,
    pub(crate) auth: Option<crate::auth::Auth>,
    pub(crate) timeouts: Timeouts,
    pub(crate) max_body: usize,
    pub(crate) throttle: Throttle,
    pub(crate) rate_limit_opt_in: bool,
    pub(crate) retry: RetryPolicy,
    pub(crate) deadline: Duration,
    pub(crate) on_rate_limited: Option<RateLimitCallback>,
    pub(crate) coordination: Coordination,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            user_agent: None,
            base_url: BaseUrl::musicbrainz(),
            allow_insecure_http: false,
            auth: None,
            timeouts: Timeouts::default(),
            max_body: 32 * 1024 * 1024,
            throttle: Throttle::shared(),
            rate_limit_opt_in: false,
            retry: RetryPolicy::default(),
            deadline: Duration::from_secs(120),
            on_rate_limited: None,
            coordination: Coordination::Off,
        }
    }
}

impl Settings {
    /// Checks the cross-field rules.
    pub(crate) fn validate(&self) -> Result<(), ConfigError> {
        if !self.base_url.is_https() {
            if !self.allow_insecure_http {
                return Err(ConfigError::InsecureHttp);
            }
            if self.auth.is_some() {
                return Err(ConfigError::InsecureAuthentication);
            }
        }
        #[cfg(feature = "oauth")]
        if let Some(auth) = &self.auth {
            auth.check(&self.base_url)?;
        }
        // An isolated limiter is loosened too: each client gets the whole
        // budget, so several of them exceed it together.
        let loosened = self.throttle.scope != ThrottleScope::Shared
            || self.throttle.interval < Duration::from_secs(1);
        if loosened && self.base_url.is_musicbrainz_org() && !self.rate_limit_opt_in {
            return Err(ConfigError::RateLimitOptInRequired);
        }
        if self.max_body == 0 {
            return Err(ConfigError::InvalidSetting {
                reason: "max_body must be positive".to_owned(),
            });
        }
        if self.deadline.is_zero() {
            return Err(ConfigError::InvalidSetting {
                reason: "the deadline must be positive".to_owned(),
            });
        }
        // A zero timeout would fail every attempt, retries included.
        if self.timeouts.connect().is_zero() || self.timeouts.total().is_zero() {
            return Err(ConfigError::InvalidSetting {
                reason: "the connect and total timeouts must be positive".to_owned(),
            });
        }
        Ok(())
    }
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings")
            .field("user_agent", &self.user_agent)
            .field("base_url", &self.base_url)
            .field("allow_insecure_http", &self.allow_insecure_http)
            .field("auth", &self.auth)
            .field("timeouts", &self.timeouts)
            .field("max_body", &self.max_body)
            .field("throttle", &self.throttle)
            .field("retry", &self.retry)
            .field("deadline", &self.deadline)
            .field("coordination", &self.coordination)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    /// The zone header names the limit; `Who` is the fallback.
    #[test]
    fn rate_limit_scope_from_headers() {
        use crate::transport::Headers;
        let scope = |pairs: &[(&str, &str)]| {
            let headers: Headers = pairs
                .iter()
                .map(|(n, v)| (n.to_string(), v.to_string()))
                .collect();
            RateLimitScope::from_headers(&headers)
        };
        assert_eq!(
            scope(&[
                ("X-RateLimit-Zone", "global"),
                ("x-ratelimit-who", "global")
            ]),
            RateLimitScope::Global
        );
        assert_eq!(
            scope(&[("x-ratelimit-who", " Global ")]),
            RateLimitScope::Global
        );
        assert_eq!(scope(&[("x-ratelimit-zone", "ip")]), RateLimitScope::Ip);
        assert_eq!(
            scope(&[("x-ratelimit-who", "ip=192.0.2.1")]),
            RateLimitScope::Ip
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "ip:192.0.2.1")]),
            RateLimitScope::Ip
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "ua")]),
            RateLimitScope::UserAgent
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "ua=python")]),
            RateLimitScope::UserAgent
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "per-user-agent")]),
            RateLimitScope::UserAgent
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "search")]),
            RateLimitScope::Search
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "iPhone")]),
            RateLimitScope::Unknown
        );
        assert_eq!(
            scope(&[("x-ratelimit-zone", "other")]),
            RateLimitScope::Unknown
        );
        assert_eq!(scope(&[]), RateLimitScope::Unknown);
        // The zone wins over the fallback.
        assert_eq!(
            scope(&[("x-ratelimit-zone", "ip"), ("x-ratelimit-who", "global")]),
            RateLimitScope::Ip
        );
    }

    #[test]
    fn secrets_compare_by_content() {
        let a = SecretString::new("meba_token-1");
        assert_eq!(a, SecretString::new("meba_token-1"));
        assert_ne!(a, SecretString::new("meba_token-2"));
        assert_ne!(a, SecretString::new("xeba_token-1"));
        assert_ne!(a, SecretString::new("meba_token-10"));
        assert_eq!(SecretString::new(""), SecretString::new(""));
        assert_eq!(a.clone(), a);
    }

    #[test]
    fn token_is_redacted() {
        let s = Settings {
            auth: Some(crate::auth::Auth::fixed(SecretString::new("hunter2"))),
            ..Settings::default()
        };
        assert!(!format!("{s:?}").contains("hunter2"));
    }

    #[test]
    fn cross_field_rules() {
        let http = BaseUrl::parse("http://localhost:5000").unwrap();
        let mut s = Settings {
            base_url: http,
            ..Settings::default()
        };
        assert_eq!(s.validate(), Err(ConfigError::InsecureHttp));
        s.allow_insecure_http = true;
        assert_eq!(s.validate(), Ok(()));
        s.auth = Some(crate::auth::Auth::fixed(SecretString::new("t")));
        assert_eq!(s.validate(), Err(ConfigError::InsecureAuthentication));

        let mut mb = Settings {
            throttle: Throttle::disabled(),
            ..Settings::default()
        };
        assert_eq!(mb.validate(), Err(ConfigError::RateLimitOptInRequired));
        mb.rate_limit_opt_in = true;
        assert_eq!(mb.validate(), Ok(()));

        // An isolated limiter per client multiplies the rate: opt-in too,
        // on musicbrainz.org only.
        let mut isolated = Settings {
            throttle: Throttle::isolated(),
            ..Settings::default()
        };
        assert_eq!(
            isolated.validate(),
            Err(ConfigError::RateLimitOptInRequired)
        );
        isolated.rate_limit_opt_in = true;
        assert_eq!(isolated.validate(), Ok(()));
        let mirror = Settings {
            throttle: Throttle::isolated(),
            base_url: BaseUrl::parse("https://mb.example").unwrap(),
            ..Settings::default()
        };
        assert_eq!(mirror.validate(), Ok(()));

        // Zero timeouts would fail every attempt.
        for timeouts in [
            Timeouts::default().with_connect(Duration::ZERO),
            Timeouts::default().with_total(Duration::ZERO),
        ] {
            let s = Settings {
                timeouts,
                ..Settings::default()
            };
            assert!(
                matches!(s.validate(), Err(ConfigError::InvalidSetting { ref reason }) if reason.contains("timeouts")),
                "{timeouts:?}"
            );
        }
    }
}
