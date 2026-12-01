//! The crate's error type.

use std::time::Duration;

use crate::config::ConfigError;
use crate::ids::InvalidId;
use crate::transport::{RawResponse, TransportError, TransportErrorKind};

/// Maximum size of a body excerpt carried by an error.
const EXCERPT_LEN: usize = 512;

/// Any error returned by this crate.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// A value given by the caller was rejected locally, before sending.
    #[error("invalid {what}: {reason}")]
    InvalidInput {
        /// What was invalid.
        what: &'static str,
        /// Why.
        reason: String,
    },
    /// The client configuration does not allow this request.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// Network, TLS or timeout failure.
    #[error("transport error: {0}")]
    Transport(#[source] TransportError),
    /// Still rate-limited (503) after the allowed attempts, or the wait
    /// would exceed the request deadline.
    ///
    /// When `saturated` is `true`, the server kept refusing requests even at
    /// the slowest rate: the cause is external — other clients on the same
    /// IP address (other software on the network, an IPv4 address shared by
    /// the Internet provider) or an overloaded server (ADR-025).
    #[error("{}", if *saturated {
        "rate limited: the server keeps refusing requests from this IP address \
         (other clients on the same IP, or server overload)"
    } else {
        "rate limited by the server"
    })]
    #[non_exhaustive]
    RateLimited {
        /// Delay requested by the server, if any.
        retry_after: Option<Duration>,
        /// The limiter was saturated: the refusals do not come from this crate's traffic.
        saturated: bool,
    },
    /// 404: the object does not exist.
    #[error("not found")]
    NotFound,
    /// 401 or 403: missing or rejected authentication.
    #[error("unauthorized")]
    Unauthorized,
    /// 400: the server rejected the request.
    #[error("bad request{}", message.as_deref().map(|m| format!(": {m}")).unwrap_or_default())]
    BadRequest {
        /// `error` field of the response.
        message: Option<String>,
        /// `help` field of the response.
        help: Option<String>,
    },
    /// Other 5xx.
    #[error("server error {status}")]
    Server {
        /// Status code.
        status: u16,
        /// `error` field of the response, if any.
        message: Option<String>,
    },
    /// Any other unexpected status.
    #[error("unexpected status {status}")]
    UnexpectedStatus {
        /// Status code.
        status: u16,
        /// First bytes of the body.
        body_excerpt: String,
    },
    /// The response could not be decoded.
    #[error("cannot decode the response at `{path}`: {source}")]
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
    BodyTooLarge {
        /// The limit, in bytes.
        limit: usize,
    },
}

impl Error {
    /// Whether retrying later may succeed.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        match self {
            Self::Transport(e) => e.is_transient(),
            Self::RateLimited { .. } => true,
            Self::Server { status, .. } => matches!(*status, 502..=504),
            _ => false,
        }
    }

    /// Whether the object does not exist.
    #[must_use]
    pub const fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound)
    }
}

impl From<InvalidId> for Error {
    fn from(e: InvalidId) -> Self {
        Self::InvalidInput {
            what: e.what(),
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

/// First bytes of a body, as lossy UTF-8. Never contains headers.
pub(crate) fn excerpt(body: &[u8]) -> String {
    let cut = body.get(..EXCERPT_LEN).unwrap_or(body);
    let mut s = String::from_utf8_lossy(cut).into_owned();
    if cut.len() < body.len() {
        s.push('…');
    }
    s
}

/// `{"error": "...", "help": "..."}` body of MusicBrainz errors.
#[derive(serde::Deserialize)]
struct ErrorBody {
    error: Option<String>,
    help: Option<String>,
}

/// Maps a non-success response to an error, from the status first, then the body.
pub(crate) fn from_status(resp: &RawResponse) -> Error {
    let retry_after = resp
        .headers
        .get("retry-after")
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map(Duration::from_secs);
    let body: Option<ErrorBody> = serde_json::from_slice(&resp.body).ok();
    let (message, help) = body.map_or((None, None), |b| (b.error, b.help));
    match resp.status {
        400 => Error::BadRequest { message, help },
        401 | 403 => Error::Unauthorized,
        404 => Error::NotFound,
        503 => Error::RateLimited {
            retry_after,
            saturated: false,
        },
        status @ 500..=599 => Error::Server { status, message },
        status => Error::UnexpectedStatus {
            status,
            body_excerpt: excerpt(&resp.body),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::Headers;

    #[test]
    fn maps_status_then_body() {
        let resp = RawResponse::new(
            400,
            Headers::new(),
            br#"{"error":"Invalid inc","help":"see doc"}"#.to_vec(),
        );
        match from_status(&resp) {
            Error::BadRequest { message, help } => {
                assert_eq!(message.as_deref(), Some("Invalid inc"));
                assert_eq!(help.as_deref(), Some("see doc"));
            }
            other => unreachable!("{other:?}"),
        }
        let html = RawResponse::new(404, Headers::new(), b"<html>".to_vec());
        assert!(from_status(&html).is_not_found());
    }

    #[test]
    fn excerpt_is_bounded() {
        let body = vec![b'a'; 2000];
        assert_eq!(excerpt(&body).chars().count(), EXCERPT_LEN + 1);
        assert_eq!(excerpt(b"short"), "short");
    }
}
