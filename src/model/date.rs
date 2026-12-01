//! Partial dates (M6).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A date of which only some parts are known: `1991`, `1991-09`,
/// `1991-09-24`, `????-07`…
///
/// A value that cannot be parsed never fails the response: it is kept
/// verbatim in [`PartialDate::Unparsed`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PartialDate {
    /// A well-formed date; each part may be unknown.
    Date {
        /// Year (may be negative).
        year: Option<i16>,
        /// Month, 1 to 12.
        month: Option<u8>,
        /// Day, 1 to 31.
        day: Option<u8>,
    },
    /// The original text, which could not be parsed.
    Unparsed(String),
}

impl PartialDate {
    /// Year, if known.
    #[must_use]
    pub const fn year(&self) -> Option<i16> {
        match self {
            Self::Date { year, .. } => *year,
            Self::Unparsed(_) => None,
        }
    }

    /// Month, if known.
    #[must_use]
    pub const fn month(&self) -> Option<u8> {
        match self {
            Self::Date { month, .. } => *month,
            Self::Unparsed(_) => None,
        }
    }

    /// Day, if known.
    #[must_use]
    pub const fn day(&self) -> Option<u8> {
        match self {
            Self::Date { day, .. } => *day,
            Self::Unparsed(_) => None,
        }
    }

    fn parse_strict(s: &str) -> Option<Self> {
        /// `Ok(None)` for an unknown part (`??`), `Err` for an invalid one.
        fn part<T: FromStr>(p: &str, len: usize) -> Result<Option<T>, ()> {
            if p.len() != len {
                Err(())
            } else if p.chars().all(|c| c == '?') {
                Ok(None)
            } else if p.chars().all(|c| c.is_ascii_digit()) {
                p.parse().map(Some).map_err(|_| ())
            } else {
                Err(())
            }
        }
        let (negative, body) = s.strip_prefix('-').map_or((false, s), |b| (true, b));
        let mut parts = body.split('-');
        let year: Option<i16> = part(parts.next()?, 4).ok()?;
        let year = if negative {
            Some(year?.checked_neg()?)
        } else {
            year
        };
        let month: Option<u8> = parts.next().map_or(Ok(None), |p| part(p, 2)).ok()?;
        let day: Option<u8> = parts.next().map_or(Ok(None), |p| part(p, 2)).ok()?;
        let valid = parts.next().is_none()
            && month.is_none_or(|m| (1..=12).contains(&m))
            && day.is_none_or(|d| (1..=31).contains(&d));
        valid.then_some(Self::Date { year, month, day })
    }
}

impl FromStr for PartialDate {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(Self::parse_strict(s).unwrap_or_else(|| Self::Unparsed(s.to_owned())))
    }
}

impl fmt::Display for PartialDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unparsed(s) => f.write_str(s),
            Self::Date { year, month, day } => {
                match year {
                    Some(y) if *y < 0 => write!(f, "-{:04}", y.unsigned_abs())?,
                    Some(y) => write!(f, "{y:04}")?,
                    None => f.write_str("????")?,
                }
                if month.is_some() || day.is_some() {
                    match month {
                        Some(m) => write!(f, "-{m:02}")?,
                        None => f.write_str("-??")?,
                    }
                }
                if let Some(d) = day {
                    write!(f, "-{d:02}")?;
                }
                Ok(())
            }
        }
    }
}

impl Serialize for PartialDate {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for PartialDate {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        Ok(match s.parse::<Self>() {
            Ok(v) => v,
            Err(never) => match never {},
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    fn p(s: &str) -> PartialDate {
        s.parse().unwrap()
    }

    #[test]
    fn parses_known_forms() {
        assert_eq!(p("1991").year(), Some(1991));
        assert_eq!(p("1991-09").month(), Some(9));
        assert_eq!(p("1991-09-24").day(), Some(24));
        let unknown_year = p("????-07");
        assert_eq!((unknown_year.year(), unknown_year.month()), (None, Some(7)));
        assert_eq!(p("-0500").year(), Some(-500));
        for s in [
            "1991",
            "1991-09",
            "1991-09-24",
            "????-07",
            "1990-??-12",
            "-0500",
        ] {
            assert_eq!(p(s).to_string(), s);
        }
    }

    #[test]
    fn garbage_is_kept_not_rejected() {
        for s in ["1991-13", "91", "1991-9-1", "abc", "1991-01-01-01", ""] {
            assert_eq!(p(s), PartialDate::Unparsed(s.to_owned()));
        }
    }

    proptest::proptest! {
        #[test]
        fn never_panics_and_display_round_trips(s in "-?[0-9?]{0,5}(-[0-9?]{0,3}){0,3}|.*") {
            let d = p(&s);
            proptest::prop_assert_eq!(p(&d.to_string()), d);
        }
    }
}
