//! Rate limiting.
//!
//! **Boundary rule:** this module imports nothing from the rest of the crate
//! (checked in CI). It is designed to be extractable as a separate crate;
//! the public types are re-exported by the configuration module.
//!
//! - Level 1: a process-wide registry gives every client of a host the same
//!   [`Limiter`] (see [`registry`]).
//! - Level 3: the interval adapts to rate-limit responses (`Adjust`).
//! - Level 2 (feature `cross-process`): a locked file shares the next slot
//!   between the processes of the machine (see `cross_process`).

#[cfg(feature = "cross-process")]
mod cross_process;
mod limiter;
mod registry;

#[cfg(all(test, feature = "cross-process"))]
pub(crate) use cross_process::LOCK_RETRY;
#[cfg(feature = "cross-process")]
pub(crate) use cross_process::{default_dir, slot_file};
pub(crate) use limiter::{
    Adjust, Demand, Limiter, LimiterConfig, Outcome, Policy, Reservation, Reserved, Transition,
};
pub use limiter::{ThrottleMode, ThrottleStats};
pub(crate) use registry::shared;

pub(crate) const DEFAULT_INTERVAL: std::time::Duration = std::time::Duration::from_secs(2);

/// Which limit a rate-limit response (`503`) comes from, read from the
/// `X-RateLimit-Zone` header.
///
/// MusicBrainz enforces several limits. Only [`Ip`](Self::Ip) depends on the
/// traffic of this machine and its network; [`Global`](Self::Global) means
/// the whole server is busy, and [`Search`](Self::Search) the search
/// server, for every client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[non_exhaustive]
pub enum RateLimitScope {
    /// The server-wide limit: MusicBrainz is busy for everybody.
    Global,
    /// The limit of the search server (`X-RateLimit-Zone: search`): searches
    /// are refused for everybody, lookups and browses may still pass.
    Search,
    /// The limit of the client's IP address (about one request per second).
    Ip,
    /// A limit on the User-Agent.
    UserAgent,
    /// No or unrecognised zone header.
    #[default]
    Unknown,
}
