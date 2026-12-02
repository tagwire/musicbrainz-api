//! Async transport based on `reqwest` (requires tokio, ADR-018).

use std::time::{Duration, Instant};

use super::{
    AsyncTransport, Headers, HttpRequest, Method, RawResponse, TransportError, TransportErrorKind,
};
use crate::config::Timeouts;

/// Async transport based on [`reqwest`] (rustls, gzip). Needs a tokio
/// runtime: sleeping uses `tokio::time::sleep`.
#[derive(Debug, Clone)]
pub struct ReqwestTransport {
    client: reqwest::Client,
}

impl ReqwestTransport {
    /// A transport with a dedicated client (redirects disabled).
    ///
    /// # Errors
    ///
    /// [`TransportError`] if the TLS backend cannot be initialised.
    pub fn new() -> Result<Self, TransportError> {
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Timeouts::default().connect_timeout())
            .build()
            .map_err(|e| TransportError::new(TransportErrorKind::Tls, Some(Box::new(e))))?;
        Ok(Self { client })
    }

    /// Reuses an application client (proxies, certificates, connections).
    ///
    /// **Caveat:** reqwest fixes the redirect policy and the connect timeout
    /// per client. Build it with `redirect(Policy::none())`, otherwise
    /// redirects bypass the crate's policy (5 at most, HTTPS only, no
    /// credentials to another host). The total timeout is still applied per
    /// request.
    #[must_use]
    pub const fn from_client(client: reqwest::Client) -> Self {
        Self { client }
    }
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
        let method = match req.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut builder = self
            .client
            .request(method, &req.url)
            .timeout(timeouts.total_timeout());
        for (name, value) in &req.headers {
            builder = builder.header(*name, value);
        }
        if let Some(body) = req.body {
            builder = builder.body(body.bytes);
        }
        let mut response = builder.send().await.map_err(classify)?;
        let status = response.status().as_u16();
        let headers: Headers = response
            .headers()
            .iter()
            .filter_map(|(n, v)| v.to_str().ok().map(|v| (n.as_str(), v.to_owned())))
            .collect();
        let mut body = Vec::new();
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
}
