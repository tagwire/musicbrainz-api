//! Rate limiting (ADR-014).
//!
//! **Boundary rule:** this module imports nothing from the rest of the crate
//! (checked in CI). It is designed to be extractable as a separate crate
//! (ADR-022); only [`ThrottleStats`] and [`ThrottleMode`] are public.
//!
//! - Level 1: a process-wide registry gives every client of a host the same
//!   [`Limiter`] (see [`registry`]).
//! - Level 3: the interval adapts to rate-limit responses (`Adjust`).
//! - Level 2 (cross-process lock file) arrives in phase 1.

mod limiter;
mod registry;

pub(crate) use limiter::{
    Adjust, Limiter, LimiterConfig, Outcome, Policy, Reservation, Transition,
};
pub use limiter::{ThrottleMode, ThrottleStats};
pub(crate) use registry::shared;
