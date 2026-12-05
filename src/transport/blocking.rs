//! Blocking transport trait.

use super::{HttpRequest, RawResponse, TransportError};
use crate::config::Timeouts;

/// Sends one request, blocking the current thread.
///
/// See the [module documentation](crate::transport) for the contract.
pub trait BlockingTransport: Send + Sync {
    /// Sends `req` and reads the whole body (at most `max_body` bytes).
    ///
    /// # Errors
    ///
    /// [`TransportError`] when no complete response could be obtained.
    /// Non-2xx statuses are **not** errors.
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> Result<RawResponse, TransportError>;

    /// Called once by `build()` with the client's timeouts, for a
    /// transport that fixes some of them at construction (reqwest sets the
    /// connect timeout per client). The default does nothing: most
    /// transports apply the [`Timeouts`] given to each `send`.
    fn configure(&mut self, timeouts: &Timeouts) {
        let _ = timeouts;
    }
}

impl<T: BlockingTransport + ?Sized> BlockingTransport for std::sync::Arc<T> {
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> Result<RawResponse, TransportError> {
        (**self).send(req, timeouts, max_body)
    }

    /// Configures the transport when this `Arc` is its only handle.
    fn configure(&mut self, timeouts: &Timeouts) {
        if let Some(t) = std::sync::Arc::get_mut(self) {
            t.configure(timeouts);
        }
    }
}
