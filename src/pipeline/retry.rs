//! Retry policy and `Retry-After` parsing.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// When and how failed attempts are retried.
///
/// Every attempt goes through the rate limiter again; the request
/// deadline bounds the whole sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RetryPolicy {
    pub(crate) max_attempts: u32,
    pub(crate) max_retry_after: Duration,
    pub(crate) backoff_base: Duration,
    pub(crate) backoff_cap: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            max_retry_after: Duration::from_secs(60),
            backoff_base: Duration::from_secs(1),
            backoff_cap: Duration::from_secs(30),
        }
    }
}

impl RetryPolicy {
    /// Sets the total number of attempts, first one included (minimum 1).
    /// Default 3.
    ///
    /// Rate-limit refusals (`503`) do not count when a rate limiter is
    /// active: the limiter spaces their retries and only the deadline
    /// bounds them. They count when the limiter is disabled.
    #[must_use]
    pub const fn with_max_attempts(mut self, n: u32) -> Self {
        self.max_attempts = if n == 0 { 1 } else { n };
        self
    }

    /// Sets the longest `Retry-After` honoured. Beyond, the request fails with
    /// [`Error::RateLimited`](crate::Error::RateLimited) instead of sleeping.
    /// Default 60 s.
    #[must_use]
    pub const fn with_max_retry_after(mut self, d: Duration) -> Self {
        self.max_retry_after = d;
        self
    }

    /// Sets the exponential backoff with full jitter: base and cap.
    /// Default 1 s, 30 s.
    #[must_use]
    pub const fn with_backoff(mut self, base: Duration, cap: Duration) -> Self {
        self.backoff_base = base;
        self.backoff_cap = cap;
        self
    }

    /// Total number of attempts, first one included.
    #[must_use]
    pub const fn max_attempts(&self) -> u32 {
        self.max_attempts
    }

    /// Longest `Retry-After` honoured.
    #[must_use]
    pub const fn max_retry_after(&self) -> Duration {
        self.max_retry_after
    }

    /// Base and cap of the exponential backoff.
    #[must_use]
    pub const fn backoff(&self) -> (Duration, Duration) {
        (self.backoff_base, self.backoff_cap)
    }

    /// Upper bound of the backoff before attempt `attempt + 1` (`attempt` ≥ 1).
    pub(crate) fn backoff_ceiling(&self, attempt: u32) -> Duration {
        let factor = 1u32
            .checked_shl(attempt.saturating_sub(1))
            .unwrap_or(u32::MAX);
        self.backoff_base
            .saturating_mul(factor)
            .min(self.backoff_cap)
    }
}

/// Parses a `Retry-After` value: delay in seconds, or an HTTP date.
/// Anything else (negative, non-numeric) is ignored.
pub(crate) fn parse_retry_after(value: &str, wall: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if let Ok(secs) = value.parse::<u64>() {
        return Some(Duration::from_secs(secs));
    }
    let at = parse_http_date(value)?;
    Some(at.duration_since(wall).unwrap_or(Duration::ZERO))
}

/// IMF-fixdate: `Sun, 06 Nov 1994 08:49:37 GMT`.
fn parse_http_date(s: &str) -> Option<SystemTime> {
    let mut parts = s.split_ascii_whitespace();
    let _weekday = parts.next()?;
    let day: u32 = parts.next()?.parse().ok()?;
    let month = match parts.next()? {
        "Jan" => 1,
        "Feb" => 2,
        "Mar" => 3,
        "Apr" => 4,
        "May" => 5,
        "Jun" => 6,
        "Jul" => 7,
        "Aug" => 8,
        "Sep" => 9,
        "Oct" => 10,
        "Nov" => 11,
        "Dec" => 12,
        _ => return None,
    };
    let year: i64 = parts.next()?.parse().ok()?;
    let mut hms = parts.next()?.split(':');
    let h: u64 = hms.next()?.parse().ok()?;
    let m: u64 = hms.next()?.parse().ok()?;
    let sec: u64 = hms.next()?.parse().ok()?;
    if parts.next()? != "GMT" || !(1..=31).contains(&day) || h > 23 || m > 59 || sec > 60 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let secs = u64::try_from(days)
        .ok()?
        .checked_mul(86_400)?
        .checked_add(h.checked_mul(3600)?)?
        .checked_add(m.checked_mul(60)?)?
        .checked_add(sec)?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}

/// Days since 1970-01-01 (H. Hinnant's algorithm), with checked arithmetic.
fn days_from_civil(y: i64, m: u32, d: u32) -> Option<i64> {
    let y = if m <= 2 { y.checked_sub(1)? } else { y };
    let era = y
        .checked_sub(if y >= 0 { 0 } else { 399 })?
        .checked_div(400)?;
    let yoe = y.checked_sub(era.checked_mul(400)?)?;
    let mp = if m > 2 {
        i64::from(m).checked_sub(3)?
    } else {
        i64::from(m).checked_add(9)?
    };
    let doy = mp
        .checked_mul(153)?
        .checked_add(2)?
        .checked_div(5)?
        .checked_add(i64::from(d))?
        .checked_sub(1)?;
    let doe = yoe
        .checked_mul(365)?
        .checked_add(yoe / 4)?
        .checked_sub(yoe / 100)?
        .checked_add(doy)?;
    era.checked_mul(146_097)?
        .checked_add(doe)?
        .checked_sub(719_468)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, reason = "tests")]
    use super::*;

    #[test]
    fn retry_after_values() {
        let wall = UNIX_EPOCH + Duration::from_secs(784_111_777); // 06 Nov 1994 08:49:37
        assert_eq!(parse_retry_after("0", wall), Some(Duration::ZERO));
        assert_eq!(parse_retry_after(" 2 ", wall), Some(Duration::from_secs(2)));
        assert_eq!(
            parse_retry_after("18446744073709551615", wall),
            Some(Duration::from_secs(u64::MAX))
        );
        assert_eq!(parse_retry_after("-5", wall), None);
        assert_eq!(parse_retry_after("soon", wall), None);
        assert_eq!(parse_retry_after("", wall), None);
        assert_eq!(
            parse_retry_after("Sun, 06 Nov 1994 08:49:47 GMT", wall),
            Some(Duration::from_secs(10))
        );
        // A date in the past means "now".
        assert_eq!(
            parse_retry_after("Sun, 06 Nov 1994 08:00:00 GMT", wall),
            Some(Duration::ZERO)
        );
        assert_eq!(
            parse_retry_after("Sun, 32 Nov 1994 08:00:00 GMT", wall),
            None
        );
    }

    /// Every month of an HTTP date (the weekday is not checked); anything
    /// else is no date.
    #[test]
    fn http_dates_of_every_month() {
        let months = [
            ("Jan", 788_918_400),
            ("Feb", 791_596_800),
            ("Mar", 794_016_000),
            ("Apr", 796_694_400),
            ("May", 799_286_400),
            ("Jun", 801_964_800),
            ("Jul", 804_556_800),
            ("Aug", 807_235_200),
            ("Sep", 809_913_600),
            ("Oct", 812_505_600),
            ("Nov", 815_184_000),
            ("Dec", 817_776_000),
        ];
        for (month, secs) in months {
            let date = format!("Wed, 01 {month} 1995 00:00:00 GMT");
            assert_eq!(
                parse_retry_after(&date, UNIX_EPOCH),
                Some(Duration::from_secs(secs)),
                "{date}"
            );
        }
        for bad in [
            "Wed, 01 Foo 1995 00:00:00 GMT",
            "Wed, 01 jan 1995 00:00:00 GMT",
            "Wed, 01 Jan 1995 00:00 GMT",
            "Wed, 01 Jan",
        ] {
            assert_eq!(parse_retry_after(bad, UNIX_EPOCH), None, "{bad}");
        }
    }

    #[test]
    fn policy_settings_read_back() {
        let p = RetryPolicy::default()
            .with_max_attempts(0)
            .with_max_retry_after(Duration::from_secs(5))
            .with_backoff(Duration::from_millis(100), Duration::from_secs(2));
        assert_eq!(p.max_attempts(), 1, "at least one attempt");
        assert_eq!(p.max_retry_after(), Duration::from_secs(5));
        assert_eq!(
            p.backoff(),
            (Duration::from_millis(100), Duration::from_secs(2))
        );
        assert_eq!(p.backoff_ceiling(10), Duration::from_secs(2));
    }

    #[test]
    fn backoff_ceiling_grows_then_caps() {
        let p = RetryPolicy::default();
        let c: Vec<_> = [1, 2, 3, 6, 40]
            .iter()
            .map(|a| p.backoff_ceiling(*a))
            .collect();
        assert_eq!(c, [1, 2, 4, 30, 30].map(Duration::from_secs).to_vec());
    }

    proptest::proptest! {
        #[test]
        fn retry_after_never_panics(s in ".*", w in 0u64..10_000_000_000) {
            let _ = parse_retry_after(&s, UNIX_EPOCH + Duration::from_secs(w));
        }
    }
}
