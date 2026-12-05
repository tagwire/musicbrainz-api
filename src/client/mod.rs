//! Clients: thin drivers around the I/O-free pipeline.

#[cfg(feature = "blocking")]
mod blocking;
mod builder;
#[cfg(any(feature = "blocking", feature = "async"))]
mod common;
#[cfg(feature = "async")]
mod nonblocking;

#[cfg(feature = "blocking")]
pub use blocking::{BlockingClient, Items, Pages};
pub use builder::{Async, Blocking, ClientBuilder, HasUserAgent, NoTransport, NoUserAgent};
#[cfg(feature = "async")]
pub use nonblocking::{Client, ItemStream, PageStream};
