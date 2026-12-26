//! Blocking transport for [`musicbrainz-api`](musicbrainz_api), based on
//! [`ureq`] 3 (rustls, gzip).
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
//! # Ok(())
//! # }
//! ```
//!
//! This crate follows the major versions of `ureq`: a new major version of
//! `ureq` is a new major version of this crate, never of `musicbrainz-api`.
//!
//! TLS is rustls with the *aws-lc-rs* provider (*ring* before
//! `ureq` 3.6), and the trusted roots are the bundled Mozilla roots
//! (`webpki-roots`), not the system store. To trust
//! a certificate authority added to the system, build an agent with
//! [`ureq::tls::RootCerts::Specific`] (or `PlatformVerifier`, after
//! enabling the `platform-verifier` feature of `ureq`) and pass it to
//! [`UreqTransport::from_agent`].
#![forbid(unsafe_code)]

use std::io::Read;

use musicbrainz_api::config::Timeouts;
use musicbrainz_api::transport::{
    BlockingTransport, Headers, HttpRequest, Method, RawResponse, TransportError,
    TransportErrorKind,
};
use musicbrainz_api::{Blocking, ClientBuilder};
/// The `ureq` version this crate is built on, for [`UreqTransport::from_agent`].
pub use ureq;
use ureq::{Agent, RequestExt};

/// A blocking client over [`UreqTransport`].
pub type BlockingClient = musicbrainz_api::BlockingClient<UreqTransport>;

/// Builder of a blocking client over a new [`UreqTransport`]. Set the
/// User-Agent, then `build()`.
pub fn builder() -> ClientBuilder<Blocking, UreqTransport> {
    ClientBuilder::blocking().transport(UreqTransport::new())
}

/// Blocking transport based on [`ureq`] (rustls, gzip).
///
/// One agent is reused for every request (connection pooling). Redirects
/// are disabled at the agent level: the core applies its own policy.
#[derive(Debug, Clone)]
pub struct UreqTransport {
    agent: Agent,
}

impl UreqTransport {
    /// A transport with a dedicated agent.
    #[must_use]
    pub fn new() -> Self {
        let agent = Agent::config_builder()
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .new_agent();
        Self { agent }
    }

    /// Reuses an application agent (proxies, certificates, connections).
    ///
    /// Redirects and timeouts are overridden per request, so the crate's
    /// policy still applies.
    #[must_use]
    pub const fn from_agent(agent: Agent) -> Self {
        Self { agent }
    }
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

/// A method added to the core after this transport was written.
fn unsupported(method: Method) -> TransportError {
    let msg = format!("HTTP method {method:?} not supported by this transport");
    TransportError::new(
        TransportErrorKind::Other,
        Some(Box::new(std::io::Error::other(msg))),
    )
}

fn classify(e: ureq::Error) -> TransportError {
    let kind = match &e {
        ureq::Error::Timeout(_) => TransportErrorKind::Timeout,
        ureq::Error::HostNotFound | ureq::Error::ConnectionFailed => TransportErrorKind::Connect,
        ureq::Error::Io(io) => match io.kind() {
            std::io::ErrorKind::TimedOut => TransportErrorKind::Timeout,
            std::io::ErrorKind::ConnectionRefused => TransportErrorKind::Connect,
            _ => TransportErrorKind::Io,
        },
        ureq::Error::Tls(_) => TransportErrorKind::Tls,
        _ => TransportErrorKind::Other,
    };
    TransportError::new(kind, Some(Box::new(e)))
}

impl BlockingTransport for UreqTransport {
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> Result<RawResponse, TransportError> {
        let method = match req.method {
            Method::Get => ureq::http::Method::GET,
            Method::Post => ureq::http::Method::POST,
            Method::Put => ureq::http::Method::PUT,
            Method::Delete => ureq::http::Method::DELETE,
            other => return Err(unsupported(other)),
        };
        let mut builder = ureq::http::Request::builder().method(method).uri(&req.url);
        for (name, value) in &req.headers {
            builder = builder.header(*name, value);
        }
        let body = req.body.map(|b| b.bytes).unwrap_or_default();
        let request = builder
            .body(body)
            .map_err(|e| TransportError::new(TransportErrorKind::Other, Some(Box::new(e))))?;
        let response = request
            .with_agent(&self.agent)
            .configure()
            .max_redirects(0)
            .http_status_as_error(false)
            .timeout_connect(Some(timeouts.connect()))
            .timeout_global(Some(timeouts.total()))
            .run()
            .map_err(classify)?;

        let status = response.status().as_u16();
        let headers: Headers = response
            .headers()
            .iter()
            .filter_map(|(n, v)| v.to_str().ok().map(|v| (n.as_str(), v.to_owned())))
            .collect();
        // Read chunk by chunk, stopping one byte past the limit.
        let limit = u64::try_from(max_body).unwrap_or(u64::MAX);
        // The announced length only sizes the buffer: it is never trusted
        // past the limit.
        let mut body = Vec::with_capacity(capacity(response.body().content_length(), max_body));
        response
            .into_body()
            .into_reader()
            .take(limit.saturating_add(1))
            .read_to_end(&mut body)
            .map_err(|e| {
                let kind = if e.kind() == std::io::ErrorKind::TimedOut {
                    TransportErrorKind::Timeout
                } else {
                    TransportErrorKind::Io
                };
                TransportError::new(kind, Some(Box::new(e)))
            })?;
        if body.len() > max_body {
            return Err(TransportError::new(
                TransportErrorKind::BodyTooLarge { limit: max_body },
                None,
            ));
        }
        Ok(RawResponse::new(status, headers, body))
    }
}

/// Largest buffer reserved from the announced length alone: beyond it, the
/// buffer grows with the bytes actually received.
const MAX_PREALLOCATION: usize = 1024 * 1024;

/// Initial capacity of the body buffer: the announced length, capped by
/// the limit (one byte past it, so that a body at the limit never grows)
/// and by [`MAX_PREALLOCATION`]. The length comes from the server: with a
/// large `max_body`, trusting it would let a response that announces a
/// huge body reserve that much memory before sending a byte.
fn capacity(content_length: Option<u64>, max_body: usize) -> usize {
    content_length
        .and_then(|n| usize::try_from(n).ok())
        .map_or(0, |n| {
            n.min(max_body.saturating_add(1)).min(MAX_PREALLOCATION)
        })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::echo_server;
    use super::*;
    use musicbrainz_api::transport::{Body, HttpRequest};
    #[test]
    fn the_announced_length_never_passes_the_limit() {
        assert_eq!(capacity(None, 100), 0);
        assert_eq!(capacity(Some(40), 100), 40);
        assert_eq!(capacity(Some(u64::MAX), 100), 101);
        // A large limit does not let the announced length reserve more.
        assert_eq!(capacity(Some(u64::MAX), usize::MAX), MAX_PREALLOCATION);
        assert_eq!(capacity(Some(1 << 40), 1 << 30), MAX_PREALLOCATION);
        assert_eq!(capacity(Some(5000), usize::MAX), 5000);
    }

    fn send(method: Method, body: Option<Body>) -> echo_server::Received {
        let (url, rx) = echo_server::start();
        let mut req =
            HttpRequest::new(method, format!("{url}/ws/2/x")).with_header("user-agent", "t");
        if let Some(body) = body {
            req = req.with_body(body);
        }
        let resp = UreqTransport::new()
            .send(req, &Timeouts::default(), 1024)
            .unwrap();
        assert_eq!(resp.status, 200);
        rx.recv().unwrap()
    }

    /// Submissions use every method: `PUT` and `DELETE` without a body
    /// (collections), `POST` with an XML body.
    #[test]
    fn sends_each_method_with_or_without_a_body() {
        for (method, name) in [(Method::Put, "PUT"), (Method::Delete, "DELETE")] {
            let (line, _, body) = send(method, None);
            assert_eq!(line, format!("{name} /ws/2/x HTTP/1.1"));
            assert_eq!(body, Vec::<u8>::new());
        }
        let xml = Body::new("application/xml; charset=UTF-8", b"<metadata/>".to_vec());
        let (line, length, body) = send(Method::Post, Some(xml));
        assert!(line.starts_with("POST /ws/2/x "), "{line}");
        assert_eq!(length.as_deref(), Some("11"));
        assert_eq!(body, b"<metadata/>");
    }
}

/// A one-request HTTP/1.1 server on 127.0.0.1 for the transport tests: it
/// answers `200` and hands back the request line and body it received.
#[cfg(test)]
mod echo_server {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]

    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::mpsc;
    use std::thread;

    /// What the server received: request line, `content-length`, body.
    pub(crate) type Received = (String, Option<String>, Vec<u8>);

    /// Starts the server; returns its base URL and the receiver of what it
    /// receives.
    pub(crate) fn start() -> (String, mpsc::Receiver<Received>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            let mut length = None;
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some((n, v)) = h.split_once(':') {
                    if n.eq_ignore_ascii_case("content-length") {
                        length = Some(v.trim().to_owned());
                    }
                }
            }
            let n = length.as_deref().map_or(0, |v| v.parse().unwrap());
            let mut body = vec![0; n];
            reader.read_exact(&mut body).unwrap();
            let mut out = stream;
            out.write_all(
                b"HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: 2\r\nconnection: close\r\n\r\n{}",
            )
            .unwrap();
            tx.send((line.trim_end().to_owned(), length, body)).unwrap();
        });
        (url, rx)
    }
}
