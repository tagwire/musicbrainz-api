//! MusicBrainz semantics of responses for the rate limiter (ADR-014).

use crate::throttle::{Adjust, Outcome, Policy};

/// A 503 (or 429) means the IP budget is exceeded: the whole limiter slows
/// down and honours `Retry-After` (already capped by the caller). Any other
/// response counts as a success towards recovery.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MbPolicy;

impl Policy for MbPolicy {
    fn on_outcome(&self, outcome: Outcome) -> Adjust {
        match outcome.status {
            429 | 503 => Adjust::SlowDown {
                min_wait: outcome.retry_after,
            },
            _ => Adjust::Success,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn only_rate_limit_statuses_slow_down() {
        let p = MbPolicy;
        let ra = Some(Duration::from_secs(3));
        assert_eq!(
            p.on_outcome(Outcome {
                status: 503,
                retry_after: ra
            }),
            Adjust::SlowDown { min_wait: ra }
        );
        for status in [200, 404, 500, 502] {
            assert_eq!(
                p.on_outcome(Outcome {
                    status,
                    retry_after: None
                }),
                Adjust::Success
            );
        }
    }
}
