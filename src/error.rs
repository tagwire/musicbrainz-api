//! The crate's error type.

use std::time::{Duration, SystemTime};

use crate::config::{ConfigError, RateLimitScope};
use crate::ids::InvalidId;
use crate::pipeline::retry::parse_retry_after;
use crate::transport::{RawResponse, TransportError, TransportErrorKind};

/// Maximum size of a body excerpt carried by an error.
const EXCERPT_LEN: usize = 512;

/// Any error returned by this crate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A value given by the caller was rejected locally, before sending.
    #[error("invalid {what}: {reason}")]
    #[non_exhaustive]
    InvalidInput {
        /// What was invalid.
        what: InputKind,
        /// Why.
        reason: String,
    },
    /// A bug in this crate: an internal state it should never reach.
    /// Please report it.
    #[error("internal error: {reason} (please report it)")]
    #[non_exhaustive]
    Internal {
        /// What went wrong.
        reason: &'static str,
    },
    /// The client configuration does not allow this request.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Network, TLS or timeout failure.
    #[error("transport error: {0}")]
    Transport(#[source] TransportError),
    /// Still rate-limited after the allowed attempts, or the wait would
    /// exceed the request deadline. MusicBrainz refuses with `503`; a `429`
    /// (from a mirror or a proxy) is handled the same way.
    ///
    /// `cause` tells the two apart: [`RateLimitCause::Refused`] when the
    /// server refused the request, [`RateLimitCause::NoSlotBeforeDeadline`]
    /// when the limiter's next slot came after the deadline. Both are worth
    /// retrying later ([`is_retryable`](Self::is_retryable)). The limiter
    /// has already slowed down for every refusal: callers do not need a
    /// back-off of their own on top of it.
    ///
    /// When `saturated` is `true`, the server kept refusing requests even at
    /// the slowest rate: the cause is external. `scope` tells
    /// which limit refused: [`RateLimitScope::Global`] means
    /// MusicBrainz is busy for everybody; [`RateLimitScope::Ip`] points at
    /// other clients on the same IP address (other software on the network,
    /// an IPv4 address shared by the Internet provider).
    #[error("{}", rate_limited_message(*cause, *saturated, *scope))]
    #[non_exhaustive]
    RateLimited {
        /// Delay requested by the server, if any.
        retry_after: Option<Duration>,
        /// The limiter was saturated: the refusals do not come from this crate's traffic.
        saturated: bool,
        /// Which limit refused the request, from the last `503` received.
        scope: RateLimitScope,
        /// What ended the request: a refusal or the deadline.
        cause: RateLimitCause,
    },
    /// The [`TokenSource`](crate::auth::TokenSource) could not supply a
    /// token; nothing was sent.
    #[error("no OAuth token available: {0}")]
    Token(#[source] crate::auth::TokenError),
    /// The server answered with an error status other than a rate-limit
    /// refusal: `400`, `401`, `403`, `404`, a `5xx`, or any other
    /// unexpected status. [`is_not_found`](Self::is_not_found),
    /// [`is_unauthorized`](Self::is_unauthorized) and
    /// [`is_forbidden`](Self::is_forbidden) name the common cases;
    /// [`status`](Self::status) gives the code.
    ///
    /// A `401` means a missing, expired or rejected token (sign in again);
    /// a `403`, a token without the needed scope (ask for other scopes).
    #[error("{}", status_message(*status, message.as_deref()))]
    #[non_exhaustive]
    Status {
        /// Status code.
        status: u16,
        /// `error` field of a JSON error body, if any.
        message: Option<String>,
        /// `help` field of a JSON error body, if any.
        help: Option<String>,
        /// First bytes of the body.
        body_excerpt: String,
        /// Delay requested by the server (`Retry-After`), if any.
        retry_after: Option<Duration>,
    },
    /// A redirect was refused: more than 5 in a row, a `Location` that
    /// cannot be followed, a redirect from HTTPS to plain HTTP, or one to
    /// another origin (only a move from HTTP to HTTPS on the same host and
    /// port is followed).
    #[error("redirect refused: {reason}")]
    #[non_exhaustive]
    Redirect {
        /// Why.
        reason: String,
    },
    /// The response could not be decoded.
    #[error("cannot decode the response at `{path}`: {source}")]
    #[non_exhaustive]
    Decode {
        /// Path of the failing value, e.g. `releases[3].media[0].tracks[7].length`.
        path: String,
        /// Underlying error.
        #[source]
        source: serde_json::Error,
        /// First bytes of the body.
        body_excerpt: String,
    },
    /// The response body exceeded the configured limit.
    #[error("response body larger than {limit} bytes")]
    #[non_exhaustive]
    BodyTooLarge {
        /// The limit, in bytes.
        limit: usize,
    },
}

/// What ended a rate-limited request ([`Error::RateLimited`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum RateLimitCause {
    /// The server refused the request: its last response was a rate-limit
    /// refusal (`503`), and no retry was possible (attempts used up, a
    /// `Retry-After` beyond the retry policy, or a retry that would end
    /// after the deadline).
    Refused,
    /// No refusal ended the request: the next slot of the limiter came
    /// after the request deadline, so the request (or its next attempt)
    /// was not sent. `scope` and `saturated` still describe the refusals
    /// that slowed the limiter down, if any.
    NoSlotBeforeDeadline,
}

impl Error {
    /// Whether retrying later may succeed: a transient transport error, a
    /// rate-limit refusal, a `502`, `503` or `504`, or a token that could
    /// not be renewed for a transient reason
    /// ([`TokenError::is_transient`](crate::auth::TokenError::is_transient)).
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Transport(e) => e.is_transient(),
            Self::RateLimited { .. } => true,
            Self::Status { status, .. } => matches!(*status, 502..=504),
            Self::Token(e) => e.is_transient(),
            _ => false,
        }
    }

    /// Whether the object does not exist (`404`).
    #[must_use]
    pub const fn is_not_found(&self) -> bool {
        matches!(self, Self::Status { status: 404, .. })
    }

    /// Whether the token was missing, expired or rejected (`401`): sign in
    /// again.
    #[must_use]
    pub const fn is_unauthorized(&self) -> bool {
        matches!(self, Self::Status { status: 401, .. })
    }

    /// Whether the token lacks the scope this request needs (`403`): ask
    /// for other scopes.
    #[must_use]
    pub const fn is_forbidden(&self) -> bool {
        matches!(self, Self::Status { status: 403, .. })
    }

    /// The HTTP status of an [`Error::Status`].
    #[must_use]
    pub const fn status(&self) -> Option<u16> {
        match self {
            Self::Status { status, .. } => Some(*status),
            _ => None,
        }
    }
}

/// What [`Error::InvalidInput`] refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum InputKind {
    /// An identifier (MBID, ISRC, GTIN, disc ID…); the reason names it.
    Identifier,
    /// The includes of a request.
    Includes,
    /// The filters of a lookup or browse request.
    Filters,
    /// A search query.
    SearchQuery,
    /// A URL lookup.
    UrlLookup,
    /// A collection request (an empty list, a private collection without
    /// a token…).
    CollectionRequest,
    /// A submission as a whole (nothing to submit…).
    Submission,
    /// A tag of a submission.
    Tag,
    /// A rating of a submission.
    Rating,
}

impl InputKind {
    /// A short name, e.g. `"search query"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Identifier => "identifier",
            Self::Includes => "includes",
            Self::Filters => "filters",
            Self::SearchQuery => "search query",
            Self::UrlLookup => "url lookup",
            Self::CollectionRequest => "collection request",
            Self::Submission => "submission",
            Self::Tag => "tag",
            Self::Rating => "rating",
        }
    }
}

impl std::fmt::Display for InputKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<InvalidId> for Error {
    fn from(e: InvalidId) -> Self {
        Self::InvalidInput {
            what: InputKind::Identifier,
            reason: e.reason().to_owned(),
        }
    }
}

impl From<TransportError> for Error {
    fn from(e: TransportError) -> Self {
        match e.kind() {
            TransportErrorKind::BodyTooLarge { limit } => Self::BodyTooLarge { limit },
            _ => Self::Transport(e),
        }
    }
}

fn status_message(status: u16, message: Option<&str>) -> String {
    let what = match status {
        400 => "bad request".to_owned(),
        401 => "unauthorized".to_owned(),
        403 => "forbidden".to_owned(),
        404 => "not found".to_owned(),
        500..=599 => format!("server error {status}"),
        _ => format!("unexpected status {status}"),
    };
    match message {
        Some(m) => format!("{what}: {m}"),
        None => what,
    }
}

fn rate_limited_message(
    cause: RateLimitCause,
    saturated: bool,
    scope: RateLimitScope,
) -> &'static str {
    match (saturated, scope) {
        (false, RateLimitScope::UserAgent) => {
            "rate limited: this User-Agent is suspended; check the application identity"
        }
        (false, _) if cause == RateLimitCause::NoSlotBeforeDeadline => {
            "rate limited: the next request slot comes after the deadline"
        }
        (_, RateLimitScope::Global) => {
            "rate limited: the MusicBrainz server is busy for every client; try again later"
        }
        (_, RateLimitScope::Search) => {
            "rate limited: the MusicBrainz search server is busy for every client; try again later"
        }
        (true, RateLimitScope::Ip) => {
            "rate limited: the server keeps refusing requests from this IP address \
             (other clients on the same IP)"
        }
        (true, RateLimitScope::UserAgent) => {
            "rate limited: the server keeps refusing requests with this User-Agent"
        }
        (true, _) => {
            "rate limited: the server keeps refusing requests \
             (other clients on the same IP, or server overload)"
        }
        (false, _) => "rate limited by the server",
    }
}

/// First bytes of a body, as lossy UTF-8. Never contains headers.
pub(crate) fn excerpt(body: &[u8]) -> String {
    let cut = body.get(..EXCERPT_LEN).unwrap_or(body);
    let mut s = String::from_utf8_lossy(cut).into_owned();
    if cut.len() < body.len() {
        s.push('…');
    }
    s
}

/// Text sent by a server, made safe to embed in an error message: control
/// characters (line breaks, ANSI escape sequences) become `U+FFFD`, so that
/// a log line holding the error cannot be split or recoloured, and the
/// text is cut after [`EXCERPT_LEN`] characters.
pub(crate) fn server_text(text: &str) -> String {
    let mut out: String = text
        .chars()
        .take(EXCERPT_LEN)
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect();
    if text.chars().nth(EXCERPT_LEN).is_some() {
        out.push('…');
    }
    out
}

/// `{"error": "...", "help": "..."}` body of MusicBrainz errors.
#[derive(serde::Deserialize)]
struct ErrorBody {
    error: Option<String>,
    help: Option<String>,
}

/// Maps a non-success response to an error, from the status first, then the body.
pub(crate) fn from_status(resp: &RawResponse) -> Error {
    // Same reading as the retry loop: seconds or an HTTP date.
    let retry_after = resp
        .headers
        .get("retry-after")
        .and_then(|v| parse_retry_after(v, SystemTime::now()));
    let body: Option<ErrorBody> = serde_json::from_slice(&resp.body).ok();
    let (message, help) = body.map_or((None, None), |b| {
        (
            b.error.as_deref().map(server_text),
            b.help.as_deref().map(server_text),
        )
    });
    match resp.status {
        429 | 503 => Error::RateLimited {
            retry_after,
            saturated: false,
            scope: RateLimitScope::from_headers(&resp.headers),
            cause: RateLimitCause::Refused,
        },
        status => Error::Status {
            status,
            message,
            help,
            body_excerpt: excerpt(&resp.body),
            retry_after,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Headers;

    /// The scope comes from the zone header, and the message
    /// names the cause.
    #[test]
    fn rate_limits_carry_their_scope() {
        let busy = RawResponse::new(
            503,
            [
                ("retry-after".to_owned(), "1".to_owned()),
                ("x-ratelimit-zone".to_owned(), "global".to_owned()),
            ]
            .into_iter()
            .collect(),
            br#"{"error": "The MusicBrainz web server is currently busy."}"#.to_vec(),
        );
        let err = from_status(&busy);
        assert!(matches!(
            err,
            Error::RateLimited {
                retry_after: Some(d),
                saturated: false,
                scope: RateLimitScope::Global,
                cause: RateLimitCause::Refused,
                ..
            } if d == Duration::from_secs(1)
        ));
        let message_for = |cause, saturated, scope| {
            Error::RateLimited {
                retry_after: None,
                saturated,
                scope,
                cause,
            }
            .to_string()
        };
        let message = |saturated, scope| message_for(RateLimitCause::Refused, saturated, scope);
        assert!(err.to_string().contains("busy for every client"));
        assert!(message(true, RateLimitScope::Global).contains("busy for every client"));
        assert!(message(false, RateLimitScope::Search).contains("search server is busy"));
        assert!(message(true, RateLimitScope::Ip).contains("this IP address"));
        assert!(message(true, RateLimitScope::UserAgent).contains("User-Agent"));
        assert!(message(true, RateLimitScope::Unknown).contains("server overload"));
        assert_eq!(
            message(false, RateLimitScope::Ip),
            "rate limited by the server"
        );
        assert_eq!(
            message(false, RateLimitScope::Unknown),
            "rate limited by the server"
        );
        // A deadline without a refusal never blames the server.
        let deadline = RateLimitCause::NoSlotBeforeDeadline;
        for scope in [
            RateLimitScope::Unknown,
            RateLimitScope::Ip,
            RateLimitScope::Global,
        ] {
            assert_eq!(
                message_for(deadline, false, scope),
                "rate limited: the next request slot comes after the deadline"
            );
        }
        // When saturated, the refusals are the reason: the message says so.
        assert!(message_for(deadline, true, RateLimitScope::Ip).contains("this IP address"));
    }

    /// An HTTP-date `Retry-After` is read as in the retry loop.
    #[test]
    fn retry_after_dates_are_read() {
        let refused = |value: &str| {
            let resp = RawResponse::new(
                503,
                [("retry-after".to_owned(), value.to_owned())]
                    .into_iter()
                    .collect(),
                Vec::new(),
            );
            match from_status(&resp) {
                Error::RateLimited { retry_after, .. } => retry_after,
                other => unreachable!("{other:?}"),
            }
        };
        let future = refused("Wed, 01 Jan 2200 00:00:00 GMT");
        assert!(
            future.is_some_and(|d| d > Duration::from_secs(100 * 365 * 86_400)),
            "{future:?}"
        );
        assert_eq!(
            refused("Sun, 06 Nov 1994 08:49:37 GMT"),
            Some(Duration::ZERO)
        );
        assert_eq!(refused("120"), Some(Duration::from_secs(120)));
        assert_eq!(refused("soon"), None);
    }

    /// 401 and 403 are told apart, and every error status
    /// keeps its code, the server's message and the start of the body.
    #[test]
    fn error_statuses_keep_their_code_and_body() {
        let status = |code: u16, body: &[u8]| {
            from_status(&RawResponse::new(code, Headers::new(), body.to_vec()))
        };
        let unauthorized = status(401, b"");
        assert!(unauthorized.is_unauthorized() && !unauthorized.is_forbidden());
        assert_eq!(unauthorized.to_string(), "unauthorized");
        let forbidden = status(403, br#"{"error":"missing scope"}"#);
        assert!(forbidden.is_forbidden() && !forbidden.is_unauthorized());
        assert_eq!(forbidden.status(), Some(403));
        assert_eq!(forbidden.to_string(), "forbidden: missing scope");
        assert!(status(404, b"").is_not_found());
        assert_eq!(status(500, b"").to_string(), "server error 500");
        assert!(status(502, b"").is_retryable());
        assert!(!status(500, b"").is_retryable());
        match status(418, b"teapot") {
            Error::Status {
                status: 418,
                body_excerpt,
                ..
            } => assert_eq!(body_excerpt, "teapot"),
            other => unreachable!("{other:?}"),
        }
        assert_eq!(status(418, b"").to_string(), "unexpected status 418");
        let headers: Headers = [("retry-after", "30")].into_iter().collect();
        match from_status(&RawResponse::new(502, headers, Vec::new())) {
            Error::Status { retry_after, .. } => {
                assert_eq!(retry_after, Some(Duration::from_secs(30)));
            }
            other => unreachable!("{other:?}"),
        }
        assert_eq!(status(200, b"").status(), Some(200));
    }

    #[test]
    fn maps_status_then_body() {
        let resp = RawResponse::new(
            400,
            Headers::new(),
            br#"{"error":"Invalid inc","help":"see doc"}"#.to_vec(),
        );
        match from_status(&resp) {
            Error::Status {
                status: 400,
                message,
                help,
                ..
            } => {
                assert_eq!(message.as_deref(), Some("Invalid inc"));
                assert_eq!(help.as_deref(), Some("see doc"));
            }
            other => unreachable!("{other:?}"),
        }
        let too_many = RawResponse::new(429, Headers::new(), Vec::new());
        assert!(matches!(
            from_status(&too_many),
            Error::RateLimited {
                cause: RateLimitCause::Refused,
                ..
            }
        ));
        let html = RawResponse::new(404, Headers::new(), b"<html>".to_vec());
        assert!(from_status(&html).is_not_found());
    }

    /// Server text in an error message cannot split or recolour a log line.
    #[test]
    fn server_text_is_neutralised() {
        let resp = RawResponse::new(
            400,
            Headers::new(),
            br#"{"error": "bad\nERROR forged line \u001b[31mred", "help": "a\rb"}"#.to_vec(),
        );
        let err = from_status(&resp);
        let shown = err.to_string();
        assert!(!shown.chars().any(char::is_control), "{shown:?}");
        assert!(
            shown.contains("bad\u{FFFD}ERROR forged line \u{FFFD}[31mred"),
            "{shown}"
        );
        assert!(
            matches!(&err, Error::Status { help: Some(h), .. } if h == "a\u{FFFD}b"),
            "{err:?}"
        );
        let long = "é".repeat(EXCERPT_LEN + 1);
        let cut = server_text(&long);
        assert_eq!(cut.chars().count(), EXCERPT_LEN + 1);
        assert!(cut.ends_with('…'));
        assert_eq!(server_text("plain"), "plain");
    }

    /// Each part of a transport failure is said once.
    #[test]
    fn transport_errors_name_their_kind_once() {
        use crate::transport::{TransportError, TransportErrorKind};
        let shown = |kind| Error::Transport(TransportError::new(kind, None)).to_string();
        assert_eq!(
            shown(TransportErrorKind::Other),
            "transport error: request failed"
        );
        assert_eq!(
            shown(TransportErrorKind::Timeout),
            "transport error: request timed out"
        );
    }

    #[test]
    fn excerpt_is_bounded() {
        let body = vec![b'a'; 2000];
        assert_eq!(excerpt(&body).chars().count(), EXCERPT_LEN + 1);
        assert_eq!(excerpt(b"short"), "short");
    }
}
