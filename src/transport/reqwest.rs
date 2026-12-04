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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use crate::transport::{Body, HttpRequest, Method, echo_server};

    async fn send(method: Method, body: Option<Body>) -> echo_server::Received {
        let (url, rx) = echo_server::start();
        let req = HttpRequest {
            method,
            url: format!("{url}/ws/2/x"),
            headers: vec![("user-agent", "t".to_owned())],
            body,
        };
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
        let xml = Body {
            content_type: "application/xml; charset=UTF-8",
            bytes: b"<metadata/>".to_vec(),
        };
        let (line, length, body) = send(Method::Post, Some(xml)).await;
        assert_eq!(line, "POST /ws/2/x HTTP/1.1");
        assert_eq!(length.as_deref(), Some("11"));
        assert_eq!(body, b"<metadata/>");
    }
}
