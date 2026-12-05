//! Rate limiting (ADR-014).
//!
//! **Boundary rule:** this module imports nothing from the rest of the crate
//! (checked in CI). It is designed to be extractable as a separate crate
//! (ADR-022); only [`ThrottleStats`] and [`ThrottleMode`] are public.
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
