//! Blocking transport based on `ureq` 3.

use std::io::Read;

use ureq::{Agent, RequestExt};

use super::{
    BlockingTransport, Headers, HttpRequest, Method, RawResponse, TransportError,
    TransportErrorKind,
};
use crate::config::Timeouts;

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
            .timeout_connect(Some(timeouts.connect_timeout()))
            .timeout_global(Some(timeouts.total_timeout()))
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
        let mut body = Vec::new();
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

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use crate::transport::{Body, HttpRequest, echo_server};

    fn send(method: Method, body: Option<Body>) -> echo_server::Received {
        let (url, rx) = echo_server::start();
        let req = HttpRequest {
            method,
            url: format!("{url}/ws/2/x"),
            headers: vec![("user-agent", "t".to_owned())],
            body,
        };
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
        let xml = Body {
            content_type: "application/xml; charset=UTF-8",
            bytes: b"<metadata/>".to_vec(),
        };
        let (line, length, body) = send(Method::Post, Some(xml));
        assert!(line.starts_with("POST /ws/2/x "), "{line}");
        assert_eq!(length.as_deref(), Some("11"));
        assert_eq!(body, b"<metadata/>");
    }
}
