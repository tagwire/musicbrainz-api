//! Async transport trait.

use std::future::Future;
use std::time::{Duration, Instant};

use super::{HttpRequest, RawResponse, TransportError};
use crate::config::Timeouts;

/// Sends one request asynchronously, sleeps, and tells the time.
///
/// The transport provides `sleep` so that the core does not depend on any
/// runtime, and `now` so that the core reads the clock that `sleep` waits
/// on. See the [module documentation](crate::transport) for the contract.
///
/// A client is built on it with
/// [`ClientBuilder::new_async()`](crate::ClientBuilder::new_async)`.transport(…)`.
///
/// # Other runtimes
///
/// `ReqwestTransport` (crate `musicbrainz-api-reqwest`) requires tokio.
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

    /// Current monotonic time, on the clock that [`sleep`](Self::sleep)
    /// waits on. The limiter, the retries and the request deadline read it.
    ///
    /// The default is [`Instant::now`]. Override it when `sleep` uses a
    /// runtime clock that can differ from the system clock, such as tokio
    /// with paused time in tests: return
    /// `tokio::time::Instant::now().into_std()`, as
    /// `ReqwestTransport` (crate `musicbrainz-api-reqwest`) does.
    /// Otherwise each wait would end before the core sees time pass, and
    /// the limiter would push every new request further back.
    ///
    /// A shared limiter (`Throttle::shared()`) has one clock: clients whose
    /// transports read different clocks must not share it. Use
    /// `Throttle::isolated()` in paused-time tests.
    fn now(&self) -> Instant {
        Instant::now()
    }

    /// Called once by `build()` with the client's timeouts, for a
    /// transport that fixes some of them at construction (reqwest sets the
    /// connect timeout per client). The default does nothing: most
    /// transports apply the [`Timeouts`] given to each `send`.
    fn configure(&mut self, timeouts: &Timeouts) {
        let _ = timeouts;
    }
}
