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
}
