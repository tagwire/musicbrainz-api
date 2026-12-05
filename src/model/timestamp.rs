//! Full timestamps (ADR-019): our own type, conversions behind features.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// An instant with the UTC offset it was written with, e.g. the `created`
/// time of a search response.
///
/// Parsed from RFC 3339, tolerantly (`Z` or `±hh:mm`, optional fraction,
/// `T` or space separator). Displayed and serialised in normalised RFC 3339.
/// Conversion to `jiff::Timestamp` with the `jiff_1` feature; for other
/// crates, build from [`unix_seconds`](Self::unix_seconds),
/// [`subsec_nanos`](Self::subsec_nanos) and
/// [`offset_minutes`](Self::offset_minutes).
///
/// ```
/// use musicbrainz_api::model::Timestamp;
///
/// let t: Timestamp = "2026-12-01T20:12:15.867Z".parse()?;
/// assert_eq!(t.unix_seconds(), 1_796_155_935);
/// assert_eq!(t.subsec_nanos(), 867_000_000);
/// assert_eq!(t.to_string(), "2026-12-01T20:12:15.867Z");
/// # Ok::<(), musicbrainz_api::model::InvalidTimestamp>(())
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Timestamp {
    unix_seconds: i64,
    nanos: u32,
    offset_minutes: i16,
}

/// A string that is not an RFC 3339 timestamp.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid timestamp `{0}`")]
pub struct InvalidTimestamp(String);

impl Timestamp {
    /// Seconds since 1970-01-01T00:00:00Z.
    #[must_use]
    pub const fn unix_seconds(&self) -> i64 {
        self.unix_seconds
    }

    /// Nanoseconds within the second.
    #[must_use]
    pub const fn subsec_nanos(&self) -> u32 {
        self.nanos
    }

    /// Offset from UTC it was written with, in minutes.
    #[must_use]
    pub const fn offset_minutes(&self) -> i16 {
        self.offset_minutes
    }

    fn parse_rfc3339(s: &str) -> Option<Self> {
        let s = s.trim();
        let bytes = s.as_bytes();
        let num = |range: std::ops::Range<usize>| -> Option<i64> {
            let part = s.get(range)?;
            if part.bytes().all(|b| b.is_ascii_digit()) {
                part.parse().ok()
            } else {
                None
            }
        };
        if bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
            return None;
        }
        if !matches!(bytes.get(10), Some(b'T' | b't' | b' ')) {
            return None;
        }
        if bytes.get(13) != Some(&b':') || bytes.get(16) != Some(&b':') {
            return None;
        }
        let (year, month, day) = (num(0..4)?, num(5..7)?, num(8..10)?);
        let (hour, minute, second) = (num(11..13)?, num(14..16)?, num(17..19)?);
        let valid = (1..=12).contains(&month)
            && (1..=days_in_month(year, month)).contains(&day)
            && hour <= 23
            && minute <= 59
            && second <= 60;
        if !valid {
            return None;
        }
        // Optional fraction, then the offset.
        let mut rest = s.get(19..)?;
        let mut nanos = 0u32;
        if let Some(frac) = rest.strip_prefix('.') {
            let digits = frac.bytes().take_while(u8::is_ascii_digit).count();
            if digits == 0 {
                return None;
            }
            let (frac_digits, after) = frac.split_at(digits);
            let kept = frac_digits.get(..digits.min(9)).unwrap_or(frac_digits);
            let mut value: u32 = kept.parse().ok()?;
            for _ in kept.len()..9 {
                value = value.checked_mul(10)?;
            }
            nanos = value;
            rest = after;
        }
        let offset_minutes: i64 = match rest {
            "Z" | "z" => 0,
            _ => {
                let sign = match rest.as_bytes().first()? {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                let hm = rest.get(1..)?;
                let (h, m) = hm.split_once(':')?;
                if h.len() != 2 || m.len() != 2 {
                    return None;
                }
                let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
                if h > 23 || m > 59 {
                    return None;
                }
                #[expect(
                    clippy::arithmetic_side_effects,
                    reason = "h <= 23 and m <= 59: at most 1439 minutes"
                )]
                let minutes = sign * (h * 60 + m);
                minutes
            }
        };
        let days = days_from_civil(year, month, day)?;
        #[expect(
            clippy::arithmetic_side_effects,
            reason = "hour <= 23, minute <= 59, second <= 60: under 86 401 seconds"
        )]
        let local = days
            .checked_mul(86_400)?
            .checked_add(hour * 3600 + minute * 60 + second)?;
        Some(Self {
            unix_seconds: local.checked_sub(offset_minutes.checked_mul(60)?)?,
            nanos,
            offset_minutes: i16::try_from(offset_minutes).ok()?,
        })
    }
}

fn is_leap(y: i64) -> bool {
    (y % 4 == 0 && y % 100 != 0) || y % 400 == 0
}

fn days_in_month(y: i64, m: i64) -> i64 {
    match m {
        2 if is_leap(y) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01 (H. Hinnant's algorithm), for years 0..=9999.
#[expect(
    clippy::arithmetic_side_effects,
    reason = "month 1..=12, day 1..=31, and `yoe` < 400 bound every unchecked \
              term; the products with an unbounded year are checked"
)]
fn days_from_civil(y: i64, m: i64, d: i64) -> Option<i64> {
    let y = if m <= 2 { y.checked_sub(1)? } else { y };
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era.checked_mul(146_097)?
        .checked_add(doe)?
        .checked_sub(719_468)
}

/// Inverse of [`days_from_civil`].
#[expect(
    clippy::arithmetic_side_effects,
    reason = "`doe` < 146 097 bounds every unchecked term; the terms with an \
              unbounded era saturate"
)]
fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z.saturating_add(719_468);
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe.saturating_add(era.saturating_mul(400)) + i64::from(m <= 2);
    (y, m, d)
}

impl FromStr for Timestamp {
    type Err = InvalidTimestamp;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_rfc3339(s).ok_or_else(|| InvalidTimestamp(s.to_owned()))
    }
}

impl fmt::Display for Timestamp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let offset = i64::from(self.offset_minutes);
        let local = self.unix_seconds.saturating_add(offset.saturating_mul(60));
        let (days, secs) = (local.div_euclid(86_400), local.rem_euclid(86_400));
        let (y, mo, d) = civil_from_days(days);
        write!(
            f,
            "{y:04}-{mo:02}-{d:02}T{:02}:{:02}:{:02}",
            secs / 3600,
            secs % 3600 / 60,
            secs % 60
        )?;
        if self.nanos != 0 {
            let frac = format!("{:09}", self.nanos);
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        if offset == 0 {
            f.write_str("Z")
        } else {
            let sign = if offset < 0 { '-' } else { '+' };
            let abs = offset.unsigned_abs();
            write!(f, "{sign}{:02}:{:02}", abs / 60, abs % 60)
        }
    }
}

impl Serialize for Timestamp {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Timestamp {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// A field that is `None` when the timestamp cannot be parsed (M8): never
/// fails the whole response.
pub(crate) fn lenient_timestamp<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Timestamp>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|s| s.parse().ok()))
}

#[cfg(feature = "jiff_1")]
impl From<Timestamp> for jiff_1::Timestamp {
    /// The offset is not kept (see [`Timestamp::offset_minutes`]).
    fn from(t: Timestamp) -> Self {
        jiff_1::Timestamp::new(t.unix_seconds, i32::try_from(t.nanos).unwrap_or(0))
            .unwrap_or(jiff_1::Timestamp::UNIX_EPOCH)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn parses_variants_and_normalises() {
        let cases = [
            (
                "2026-12-01T20:12:15.867Z",
                1_796_155_935,
                "2026-12-01T20:12:15.867Z",
            ),
            (
                "2026-12-01 20:12:15Z",
                1_796_155_935,
                "2026-12-01T20:12:15Z",
            ),
            (
                "2026-12-01T21:12:15+01:00",
                1_796_155_935,
                "2026-12-01T21:12:15+01:00",
            ),
            ("1970-01-01T00:00:00Z", 0, "1970-01-01T00:00:00Z"),
            (
                "1969-12-31T23:59:59-00:30",
                1_799,
                "1969-12-31T23:59:59-00:30",
            ),
            (
                "2000-02-29T00:00:00.123456789123Z",
                951_782_400,
                "2000-02-29T00:00:00.123456789Z",
            ),
        ];
        for (input, secs, display) in cases {
            let t: Timestamp = input.parse().unwrap();
            assert_eq!(t.unix_seconds(), secs, "{input}");
            assert_eq!(t.to_string(), display, "{input}");
        }
    }

    #[test]
    fn rejects_garbage() {
        for s in [
            "",
            "2026-13-01T00:00:00Z",
            "2026-02-30T00:00:00Z",
            "2026-12-01",
            "2026-12-01T25:00:00Z",
            "2026-12-01T00:00:00",
            "2026-12-01T00:00:00+1:00",
            "x",
        ] {
            assert!(s.parse::<Timestamp>().is_err(), "{s}");
        }
    }

    #[cfg(feature = "jiff_1")]
    #[test]
    fn converts_to_jiff() {
        let t: Timestamp = "2026-12-01T21:12:15.5+01:00".parse().unwrap();
        let j = jiff_1::Timestamp::from(t);
        assert_eq!(j.as_second(), 1_796_155_935);
        assert_eq!(j.subsec_nanosecond(), 500_000_000);
    }

    proptest::proptest! {
        #[test]
        fn never_panics(s in ".*") {
            let _ = s.parse::<Timestamp>();
        }

        #[test]
        fn display_round_trips(secs in -62_000_000_000i64..253_000_000_000, nanos in 0u32..1_000_000_000, off in -1439i16..1440) {
            let t = Timestamp { unix_seconds: secs, nanos, offset_minutes: off };
            let s = t.to_string();
            proptest::prop_assert_eq!(s.parse::<Timestamp>().unwrap(), t, "{}", s);
        }
    }
}
