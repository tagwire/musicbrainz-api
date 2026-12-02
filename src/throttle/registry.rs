//! Process-wide registry of limiters, one per host (ADR-014, level 1).
//!
//! This is the only global state of the crate: a *budget*, not a client
//! (compatible with ADR-009).

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex, PoisonError};

use super::limiter::{Limiter, LimiterConfig};

static REGISTRY: LazyLock<Mutex<HashMap<String, Arc<Limiter>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Returns the limiter shared by every client of `host_key`
/// (scheme + host + port). If it already exists, it is made at least as
/// conservative as `config`.
pub(crate) fn shared(host_key: &str, config: LimiterConfig) -> Arc<Limiter> {
    let mut registry = REGISTRY.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(existing) = registry.get(host_key) {
        existing.tighten(config);
        return Arc::clone(existing);
    }
    let limiter = Limiter::new(config);
    registry.insert(host_key.to_owned(), Arc::clone(&limiter));
    limiter
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_host_shares_and_different_hosts_do_not() {
        let a = shared("https://registry-test-a:443", LimiterConfig::default());
        let b = shared("https://registry-test-a:443", LimiterConfig::default());
        let c = shared("https://registry-test-b:443", LimiterConfig::default());
        assert!(Arc::ptr_eq(&a, &b));
        assert!(!Arc::ptr_eq(&a, &c));
    }
}
