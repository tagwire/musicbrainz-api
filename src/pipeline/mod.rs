//! The single processing chain, without I/O (ADR-002, ADR-020).
//!
//! Order: request → *(future: cache)* → limiter → transport → parsing and
//! policies → *(future: storage)*. [`Call`] stays internal so that a cache
//! can be inserted later without breaking the public API.

mod call;
mod mb_policy;
pub(crate) mod retry;

use std::sync::Arc;

pub(crate) use call::{Call, Clock, Event, Step};
pub use retry::RetryPolicy;

use crate::config::{Settings, ThrottleScope};
use crate::throttle::{self, Demand, Limiter, LimiterConfig};

/// State shared by the clones of a client.
#[derive(Debug)]
pub(crate) struct Shared {
    pub(crate) settings: Settings,
    pub(crate) limiter: Option<Arc<Limiter>>,
    /// The client's settings, applied by the limiter until the last clone
    /// of the client and its last in-flight request are gone.
    _demand: Option<Demand>,
}

impl Shared {
    /// Picks the limiter (process registry, isolated, or none).
    pub(crate) fn new(settings: Settings) -> Self {
        let config = LimiterConfig {
            base_interval: settings.throttle.interval,
            ..LimiterConfig::default()
        };
        let config = LimiterConfig {
            max_interval: config.max_interval.max(config.base_interval),
            ..config
        };
        let demand = match settings.throttle.scope {
            ThrottleScope::Shared => {
                Some(throttle::shared(&settings.base_url.host_key(), config).join(config))
            }
            ThrottleScope::Isolated => Some(Limiter::new(config).join(config)),
            ThrottleScope::Disabled => None,
        };
        let limiter = demand.as_ref().map(|d| Arc::clone(d.limiter()));
        #[cfg(feature = "cross-process")]
        if let Some(limiter) = &limiter {
            use crate::config::Coordination;
            let dir = match &settings.coordination {
                Coordination::Off => None,
                Coordination::DefaultDir => throttle::default_dir(),
                Coordination::Dir(d) => Some(d.clone()),
            };
            if let Some(dir) = dir {
                limiter.coordinate(throttle::slot_file(&dir, &settings.base_url.host_key()));
            }
        }
        Self {
            settings,
            limiter,
            _demand: demand,
        }
    }
}
