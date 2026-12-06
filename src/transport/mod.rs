//! Transports: the only code that touches the network.
//!
//! A transport sends one [`HttpRequest`] and returns a [`RawResponse`]
//! (async transports also sleep and give the time their sleeps use). Everything else — rate limiting,
//! retries, redirects, authentication, parsing — lives in the I/O-free core,
//! so it behaves identically whatever the transport.
//!
//! Requirements for an implementation:
//! - do **not** follow redirects (the core applies its own policy);
//! - stop reading the body as soon as it exceeds `max_body` and return
//!   [`TransportErrorKind::BodyTooLarge`];
//! - honour [`Timeouts`](crate::config::Timeouts);
//! - return non-2xx responses as `Ok(RawResponse)`, not as errors.

use std::error::Error as StdError;
use std::fmt;

#[cfg(feature = "blocking")]
mod blocking;
#[cfg(feature = "async")]
mod nonblocking;

#[cfg(feature = "blocking")]
pub use blocking::BlockingTransport;
#[cfg(feature = "async")]
pub use nonblocking::AsyncTransport;

/// HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Method {
    /// `GET`
    Get,
    /// `POST`
    Post,
    /// `PUT`
    Put,
    /// `DELETE`
    Delete,
}

impl Method {
    /// The method name, e.g. `"GET"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Delete => "DELETE",
        }
    }

    /// Whether repeating the request has no additional effect.
    #[must_use]
    pub const fn is_idempotent(self) -> bool {
        matches!(self, Self::Get | Self::Put | Self::Delete)
    }
}

/// A request body.
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Body {
    /// Value of the `Content-Type` header.
    pub content_type: &'static str,
    /// Raw bytes.
    pub bytes: Vec<u8>,
}

impl Body {
    /// A body of `content_type`, for testing a transport.
    #[must_use]
    pub const fn new(content_type: &'static str, bytes: Vec<u8>) -> Self {
        Self {
            content_type,
            bytes,
        }
    }
}

impl fmt::Debug for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Body")
            .field("content_type", &self.content_type)
            .field("len", &self.bytes.len())
            .finish()
    }
}

/// A fully built HTTP request, ready to be sent by a transport.
#[derive(Clone)]
#[non_exhaustive]
pub struct HttpRequest {
    /// Method.
    pub method: Method,
    /// Absolute, already encoded URL.
    pub url: String,
    /// Headers (name, value). Names are lowercase.
    pub headers: Vec<(&'static str, String)>,
    /// Optional body.
    pub body: Option<Body>,
}

impl HttpRequest {
    /// A request without headers nor body, for testing a transport: the
    /// core builds the real ones.
    #[must_use]
    pub fn new(method: Method, url: impl Into<String>) -> Self {
        Self {
            method,
            url: url.into(),
            headers: Vec::new(),
            body: None,
        }
    }

    /// Adds a header (`name` in lowercase).
    #[must_use]
    pub fn with_header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }

    /// Sets the body.
    #[must_use]
    pub fn with_body(mut self, body: Body) -> Self {
        self.body = Some(body);
        self
    }

    /// Value of the first header named `name` (lowercase).
    #[must_use]
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| v.as_str())
    }
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(n, v)| {
                if *n == "authorization" {
                    (*n, "<redacted>")
                } else {
                    (*n, v.as_str())
                }
            })
            .collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &headers)
            .field("body", &self.body)
            .finish()
    }
}

/// Response headers, names in lowercase.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Headers(Vec<(String, String)>);

impl Headers {
    /// Empty header list.
    #[must_use]
    pub const fn new() -> Self {
        Self(Vec::new())
    }

    /// Adds a header (the name is lowercased).
    pub fn push(&mut self, name: &str, value: impl Into<String>) {
        self.0.push((name.to_ascii_lowercase(), value.into()));
    }

    /// Value of the first header named `name` (case-insensitive).
    #[must_use]
    pub fn get(&self, name: &str) -> Option<&str> {
        self.0
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    /// Iterates over (name, value) pairs.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(n, v)| (n.as_str(), v.as_str()))
    }
}

impl<N: AsRef<str>, V: Into<String>> FromIterator<(N, V)> for Headers {
    fn from_iter<I: IntoIterator<Item = (N, V)>>(iter: I) -> Self {
        let mut h = Self::new();
        for (n, v) in iter {
            h.push(n.as_ref(), v);
        }
        h
    }
}

/// A response whose body has been read completely (and bounded).
#[derive(Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RawResponse {
    /// HTTP status code.
    pub status: u16,
    /// Headers.
    pub headers: Headers,
    /// Body bytes, at most `max_body` long.
    pub body: Vec<u8>,
}

impl RawResponse {
    /// Builds a response.
    #[must_use]
    pub const fn new(status: u16, headers: Headers, body: Vec<u8>) -> Self {
        Self {
            status,
            headers,
            body,
        }
    }
}

impl fmt::Debug for RawResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RawResponse")
            .field("status", &self.status)
            .field("headers", &self.headers)
            .field("body_len", &self.body.len())
            .finish()
    }
}

/// Classification of a transport failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TransportErrorKind {
    /// Could not connect (DNS, refused, reset before sending).
    Connect,
    /// A timeout expired.
    Timeout,
    /// I/O error while exchanging data.
    Io,
    /// TLS failure.
    Tls,
    /// The body exceeded the configured limit.
    BodyTooLarge {
        /// The limit, in bytes.
        limit: usize,
    },
    /// Anything else.
    Other,
}

/// A transport failed to obtain a response.
#[derive(Debug)]
pub struct TransportError {
    kind: TransportErrorKind,
    source: Option<Box<dyn StdError + Send + Sync>>,
}

impl TransportError {
    /// Creates an error of the given kind, with an optional cause.
    #[must_use]
    pub fn new(kind: TransportErrorKind, source: Option<Box<dyn StdError + Send + Sync>>) -> Self {
        Self { kind, source }
    }

    /// The classification.
    #[must_use]
    pub const fn kind(&self) -> TransportErrorKind {
        self.kind
    }

    /// Whether retrying may succeed (connection problems, timeouts).
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        matches!(
            self.kind,
            TransportErrorKind::Connect | TransportErrorKind::Timeout
        )
    }
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind {
            TransportErrorKind::Connect => f.write_str("connection failed"),
            TransportErrorKind::Timeout => f.write_str("request timed out"),
            TransportErrorKind::Io => f.write_str("I/O error"),
            TransportErrorKind::Tls => f.write_str("TLS error"),
            TransportErrorKind::BodyTooLarge { limit } => {
                write!(f, "response body larger than {limit} bytes")
            }
            TransportErrorKind::Other => f.write_str("transport error"),
        }
    }
}

impl StdError for TransportError {
    fn source(&self) -> Option<&(dyn StdError + 'static)> {
        self.source
            .as_deref()
            .map(|e| e as &(dyn StdError + 'static))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    /// A request logged with `{:?}` never shows the token, and keeps
    /// every other header readable.
    #[test]
    fn debug_hides_the_token_only() {
        let request = HttpRequest::new(Method::Post, "https://musicbrainz.org/ws/2/tag")
            .with_header("authorization", "Bearer meba_secret")
            .with_header("user-agent", "MyTagger/1.2.0 ( me@example.com )");
        let shown = format!("{request:?}");
        assert!(!shown.contains("meba_secret"), "{shown}");
        assert!(
            shown.contains(r#"("authorization", "<redacted>")"#),
            "{shown}"
        );
        assert!(shown.contains("MyTagger/1.2.0"), "{shown}");
        assert!(shown.contains("Post"), "{shown}");
    }

    /// The messages users see, and which failures are worth retrying.
    #[test]
    fn transport_errors_say_what_failed() {
        let cases = [
            (TransportErrorKind::Connect, "connection failed", true),
            (TransportErrorKind::Timeout, "request timed out", true),
            (TransportErrorKind::Io, "I/O error", false),
            (TransportErrorKind::Tls, "TLS error", false),
            (
                TransportErrorKind::BodyTooLarge { limit: 1024 },
                "response body larger than 1024 bytes",
                false,
            ),
            (TransportErrorKind::Other, "transport error", false),
        ];
        for (kind, message, transient) in cases {
            let e = TransportError::new(kind, None);
            assert_eq!(e.to_string(), message);
            assert_eq!(e.kind(), kind);
            assert_eq!(e.is_transient(), transient, "{kind:?}");
            assert!(std::error::Error::source(&e).is_none());
        }
        let cause = std::io::Error::other("reset by peer");
        let e = TransportError::new(TransportErrorKind::Io, Some(Box::new(cause)));
        assert_eq!(
            std::error::Error::source(&e).unwrap().to_string(),
            "reset by peer"
        );
    }

    #[test]
    fn methods_are_named() {
        let names = [Method::Get, Method::Post, Method::Put, Method::Delete].map(Method::as_str);
        assert_eq!(names, ["GET", "POST", "PUT", "DELETE"]);
    }
}
