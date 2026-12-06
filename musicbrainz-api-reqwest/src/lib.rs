//! Async transport for [`musicbrainz-api`](musicbrainz_api), based on
//! [`reqwest`] (rustls, gzip). Needs a tokio runtime.
//!
//! ```no_run
//! # async fn demo() -> Result<(), musicbrainz_api::Error> {
//! use musicbrainz_api::prelude::*;
//!
//! let client = musicbrainz_api_reqwest::builder()?
//!     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
//!     .build()?;
//! let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
//! let artist = client.lookup(nirvana).send().await?;
//! # Ok(())
//! # }
//! ```
//!
//! This crate follows the minor versions of `reqwest` 0.x (and later its
//! major versions): moving to a new one is a new major version of this
//! crate, never of `musicbrainz-api`.
//!
//! TLS is rustls with the *aws-lc-rs* provider (building it needs a C
//! compiler and `cmake`), and certificates are checked against the system
//! store. To trust another certificate authority, build a client with
//! [`reqwest::ClientBuilder::add_root_certificate`] and pass it to
//! [`ReqwestTransport::from_client`].
#![forbid(unsafe_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use musicbrainz_api::config::Timeouts;
use musicbrainz_api::transport::{
    AsyncTransport, Headers, HttpRequest, Method, RawResponse, TransportError, TransportErrorKind,
};
use musicbrainz_api::{Async, ClientBuilder};
/// The `reqwest` version this crate is built on, for
/// [`ReqwestTransport::from_client`].
pub use reqwest;

/// An async client over [`ReqwestTransport`].
pub type Client = musicbrainz_api::Client<ReqwestTransport>;

/// Builder of an async client over a new [`ReqwestTransport`]. Set the
/// User-Agent, then `build()`.
///
/// # Errors
///
/// [`TransportError`] if the TLS backend cannot be initialised.
pub fn builder() -> Result<ClientBuilder<Async, ReqwestTransport>, TransportError> {
    Ok(ClientBuilder::new_async().transport(ReqwestTransport::new()?))
}

/// Async transport based on [`reqwest`] (rustls, gzip). Needs a tokio
/// runtime: sleeping uses `tokio::time::sleep`.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
    /// Built by this crate (`new`), so rebuilt with the client's connect
    /// timeout; an application client (`from_client`) is left as is.
    dedicated: bool,
    /// Why `configure` could not rebuild the dedicated client with the
    /// configured connect timeout: every request then fails with it,
    /// rather than run silently with another timeout.
    unconfigured: Option<Arc<TransportError>>,
}

/// `configure` could not apply the connect timeout.
#[derive(Debug)]
struct NotConfigured(Arc<TransportError>);

impl std::fmt::Display for NotConfigured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the reqwest client could not be rebuilt with the configured connect timeout")
    }
}

impl std::error::Error for NotConfigured {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.0)
    }
}

/// A client with redirects disabled and the given connect timeout.
fn dedicated_client(connect: Duration) -> Result<reqwest::Client, TransportError> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect)
        .build()
        .map_err(|e| TransportError::new(TransportErrorKind::Other, Some(Box::new(e))))
}

impl ReqwestTransport {
    /// A transport with a dedicated client (redirects disabled). The
    /// client's connect timeout ([`Timeouts::with_connect`]) is applied when the
    /// `musicbrainz-api` client is built.
    ///
    /// # Errors
    ///
    /// [`TransportError`] if the TLS backend cannot be initialised.
    pub fn new() -> Result<Self, TransportError> {
        Ok(Self {
            client: dedicated_client(Timeouts::default().connect())?,
            dedicated: true,
            unconfigured: None,
        })
    }

    /// Reuses an application client (proxies, certificates, connections).
    ///
    /// **Caveat:** reqwest fixes the redirect policy and the connect timeout
    /// per client. Build it with `redirect(Policy::none())`, or use
    /// [`from_builder`](Self::from_builder), which does it for you: a
    /// response reached through a redirect the client followed itself is
    /// refused with a [`TransportError`], since it bypassed the crate's
    /// policy (5 at most, same origin, never down to HTTP), but only once
    /// the redirected request has been sent, body included. Its own connect
    /// timeout applies, not [`Timeouts::with_connect`]. The total timeout is
    /// still applied per request.
    #[must_use]
    pub const fn from_client(client: reqwest::Client) -> Self {
        Self {
            client,
            dedicated: false,
            unconfigured: None,
        }
    }

    /// Builds the client from an application builder (proxies,
    /// certificates), with redirects disabled whatever the builder said:
    /// the crate's redirect policy always applies, and no request is ever
    /// sent to a server it would refuse. As with
    /// [`from_client`](Self::from_client), the builder's connect timeout
    /// applies, not [`Timeouts::with_connect`].
    ///
    /// # Errors
    ///
    /// [`TransportError`] if reqwest cannot build the client (TLS backend,
    /// invalid certificate).
    pub fn from_builder(builder: reqwest::ClientBuilder) -> Result<Self, TransportError> {
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| TransportError::new(TransportErrorKind::Other, Some(Box::new(e))))?;
        Ok(Self::from_client(client))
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

/// The application client followed a redirect itself.
fn followed_a_redirect() -> TransportError {
    let msg = "the reqwest client followed a redirect: build it with \
               `redirect(Policy::none())`";
    TransportError::new(
        TransportErrorKind::Other,
        Some(Box::new(std::io::Error::other(msg))),
    )
}

fn classify(e: reqwest::Error) -> TransportError {
    let kind = if e.is_timeout() {
        TransportErrorKind::Timeout
    } else if e.is_connect() {
        TransportErrorKind::Connect
    } else if e.is_body() || e.is_decode() {
        TransportErrorKind::Io
    } else {
        TransportErrorKind::Other
    };
    TransportError::new(kind, Some(Box::new(e)))
}

impl AsyncTransport for ReqwestTransport {
    async fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> Result<RawResponse, TransportError> {
        if let Some(e) = &self.unconfigured {
            return Err(TransportError::new(
                TransportErrorKind::Other,
                Some(Box::new(NotConfigured(Arc::clone(e)))),
            ));
        }
        let method = match req.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
            other => return Err(unsupported(other)),
        };
        let requested = reqwest::Url::parse(&req.url)
            .map_err(|e| TransportError::new(TransportErrorKind::Other, Some(Box::new(e))))?;
        let mut builder = self
            .client
            .request(method, requested.clone())
            .timeout(timeouts.total());
        for (name, value) in &req.headers {
            builder = builder.header(*name, value);
        }
        if let Some(body) = req.body {
            builder = builder.body(body.bytes);
        }
        let mut response = builder.send().await.map_err(classify)?;
        if response.url().as_str() != requested.as_str() {
            return Err(followed_a_redirect());
        }
        let status = response.status().as_u16();
        let headers: Headers = response
            .headers()
            .iter()
            .filter_map(|(n, v)| v.to_str().ok().map(|v| (n.as_str(), v.to_owned())))
            .collect();
        // The announced length only sizes the buffer: it is never trusted
        // past the limit.
        let mut body = Vec::with_capacity(capacity(response.content_length(), max_body));
        while let Some(chunk) = response.chunk().await.map_err(classify)? {
            if body.len().saturating_add(chunk.len()) > max_body {
                return Err(TransportError::new(
                    TransportErrorKind::BodyTooLarge { limit: max_body },
                    None,
                ));
            }
            body.extend_from_slice(&chunk);
        }
        Ok(RawResponse::new(status, headers, body))
    }

    async fn sleep(&self, d: Duration) {
        tokio::time::sleep(d).await;
    }

    /// tokio's clock, which `sleep` waits on (paused time included).
    fn now(&self) -> Instant {
        tokio::time::Instant::now().into_std()
    }

    /// Rebuilds a dedicated client with the connect timeout: reqwest fixes
    /// it per client. An application client is left as is. Should the
    /// rebuild fail (it succeeded in `new`), every request fails with a
    /// [`TransportError`] that says so, instead of running with another
    /// connect timeout than the configured one.
    fn configure(&mut self, timeouts: &Timeouts) {
        if self.dedicated {
            match dedicated_client(timeouts.connect()) {
                Ok(client) => {
                    self.client = client;
                    self.unconfigured = None;
                }
                Err(e) => self.unconfigured = Some(Arc::new(e)),
            }
        }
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
    use musicbrainz_api::transport::{Body, HttpRequest, Method};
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

    /// The client's connect timeout reaches the dedicated reqwest client.
    /// The address is not routable: without the 300 ms timeout, the
    /// connection would wait reqwest's default 10 s (where the network
    /// does not refuse it at once).
    #[tokio::test]
    async fn the_connect_timeout_is_applied() {
        let mut t = ReqwestTransport::new().unwrap();
        t.configure(&Timeouts::default().with_connect(Duration::from_millis(300)));
        let req = HttpRequest::new(Method::Get, "http://10.255.255.1:81/");
        let start = Instant::now();
        let err = t.send(req, &Timeouts::default(), 1024).await.unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(5), "{err:?}");
        // An application client is never replaced.
        let mut app = ReqwestTransport::from_client(reqwest::Client::new());
        app.configure(&Timeouts::default());
        assert!(!app.dedicated);
    }

    /// A client that could not be rebuilt with the connect timeout fails
    /// every request, saying why, instead of using another timeout.
    #[tokio::test]
    async fn a_failed_configuration_fails_every_request() {
        use std::error::Error as _;
        let cause = TransportError::new(TransportErrorKind::Tls, None);
        let t = ReqwestTransport {
            unconfigured: Some(Arc::new(cause)),
            ..ReqwestTransport::new().unwrap()
        };
        let req = HttpRequest::new(Method::Get, "http://127.0.0.1:9/");
        let err = t.send(req, &Timeouts::default(), 1024).await.unwrap_err();
        assert_eq!(err.kind(), TransportErrorKind::Other);
        let why = err.source().unwrap();
        assert!(why.to_string().contains("connect timeout"), "{why}");
        let inner = why.source().unwrap().downcast_ref::<TransportError>();
        assert_eq!(
            inner.map(TransportError::kind),
            Some(TransportErrorKind::Tls)
        );
    }

    async fn send(method: Method, body: Option<Body>) -> echo_server::Received {
        let (url, rx) = echo_server::start();
        let mut req =
            HttpRequest::new(method, format!("{url}/ws/2/x")).with_header("user-agent", "t");
        if let Some(body) = body {
            req = req.with_body(body);
        }
        let resp = ReqwestTransport::new()
            .unwrap()
            .send(req, &Timeouts::default(), 1024)
            .await
            .unwrap();
        assert_eq!(resp.status, 200);
        tokio::task::spawn_blocking(move || rx.recv().unwrap())
            .await
            .unwrap()
    }

    /// As for `ureq`: `PUT` and `DELETE` without a body, `POST` with one.
    #[tokio::test]
    async fn sends_each_method_with_or_without_a_body() {
        for (method, name) in [(Method::Put, "PUT"), (Method::Delete, "DELETE")] {
            let (line, _, body) = send(method, None).await;
            assert_eq!(line, format!("{name} /ws/2/x HTTP/1.1"));
            assert_eq!(body, Vec::<u8>::new());
        }
        let xml = Body::new("application/xml; charset=UTF-8", b"<metadata/>".to_vec());
        let (line, length, body) = send(Method::Post, Some(xml)).await;
        assert_eq!(line, "POST /ws/2/x HTTP/1.1");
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
