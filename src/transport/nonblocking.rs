//! Async transport trait.

use std::future::Future;
use std::time::Duration;

use super::{HttpRequest, RawResponse, TransportError};
use crate::config::Timeouts;

/// Sends one request asynchronously, and sleeps.
///
/// The transport provides `sleep` so that the core does not depend on any
/// runtime. See the [module documentation](crate::transport) for the
/// contract.
///
/// # Other runtimes
///
/// [`ReqwestTransport`](crate::transport::ReqwestTransport) requires tokio.
/// For another runtime, implement this trait on top of its HTTP client and
/// timer:
///
/// ```ignore
/// struct SmolTransport { /* an HTTP client */ }
///
/// impl AsyncTransport for SmolTransport {
///     async fn send(&self, req: HttpRequest, t: &Timeouts, max_body: usize)
///         -> Result<RawResponse, TransportError>
///     {
///         // 1. build the request from req.method, req.url, req.headers, req.body;
///         // 2. disable redirects, apply t.connect_timeout() and t.total_timeout();
///         // 3. read the body chunk by chunk, failing with
///         //    TransportErrorKind::BodyTooLarge beyond max_body;
///         // 4. return RawResponse::new(status, headers, body), whatever the status.
///         todo!()
///     }
///
///     async fn sleep(&self, d: Duration) {
///         smol::Timer::after(d).await;
///     }
/// }
/// ```
pub trait AsyncTransport: Send + Sync {
    /// Sends `req` and reads the whole body (at most `max_body` bytes).
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> impl Future<Output = Result<RawResponse, TransportError>> + Send;

    /// Sleeps for `d`.
    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send;
}
