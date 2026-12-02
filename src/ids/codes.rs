//! Standard codes used as lookup keys: ISRC (recordings), ISWC (works).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::InvalidId;

/// International Standard Recording Code, e.g. `USGF19942501`.
///
/// Parsed leniently (case, hyphens and spaces ignored) and stored in its
/// normalised 12-character form: 2-letter country, 3 alphanumeric
/// characters (registrant), 7 digits (year, designation).
///
/// ```
/// use musicbrainz_api::ids::Isrc;
///
/// let isrc: Isrc = "us-gf1-99-42501".parse()?;
/// assert_eq!(isrc.as_str(), "USGF19942501");
/// assert!("USGF1994250".parse::<Isrc>().is_err());
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Isrc([u8; 12]);

impl Isrc {
    /// The normalised code.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Only ASCII is ever stored.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl FromStr for Isrc {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let invalid = || InvalidId::new("isrc", format!("`{s}` is not an ISRC"));
        let mut out = [0u8; 12];
        let mut n = 0usize;
        for c in s.trim().chars().filter(|c| !matches!(c, '-' | ' ')) {
            let slot = out.get_mut(n).ok_or_else(invalid)?;
            let ok = match n {
                0 | 1 => c.is_ascii_alphabetic(),
                2..=4 => c.is_ascii_alphanumeric(),
                _ => c.is_ascii_digit(),
            };
            if !ok {
                return Err(invalid());
            }
            *slot = u8::try_from(c.to_ascii_uppercase()).map_err(|_| invalid())?;
            n = n.saturating_add(1);
        }
        if n == 12 {
            Ok(Self(out))
        } else {
            Err(invalid())
        }
    }
}

/// International Standard Musical Work Code, e.g. `T-345.246.800-1`.
///
/// Accepts `T3452468001`, `T-345.246.800-1` and lowercase forms; stored in
/// the dotted form MusicBrainz uses. The check digit is not verified:
/// MusicBrainz holds some ISWCs with a wrong one.
///
/// ```
/// use musicbrainz_api::ids::Iswc;
///
/// let iswc: Iswc = "t3452468001".parse()?;
/// assert_eq!(iswc.as_str(), "T-345.246.800-1");
/// assert!("T-345.246.800".parse::<Iswc>().is_err());
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Iswc([u8; 15]);

impl Iswc {
    /// The normalised code, `T-ddd.ddd.ddd-d`.
    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl FromStr for Iswc {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let invalid = || InvalidId::new("iswc", format!("`{s}` is not an ISWC"));
        let trimmed = s.trim();
        let rest = trimmed.strip_prefix(['T', 't']).ok_or_else(invalid)?;
        let mut digits = [0u8; 10];
        let mut n = 0usize;
        for c in rest.chars().filter(|c| !matches!(c, '-' | '.' | ' ')) {
            let slot = digits.get_mut(n).ok_or_else(invalid)?;
            if !c.is_ascii_digit() {
                return Err(invalid());
            }
            *slot = u8::try_from(c).map_err(|_| invalid())?;
            n = n.saturating_add(1);
        }
        if n != 10 {
            return Err(invalid());
        }
        // T-ddd.ddd.ddd-d: the digits go to every position but these.
        let mut out = *b"T-ddd.ddd.ddd-d";
        let positions = [2, 3, 4, 6, 7, 8, 10, 11, 12, 14];
        for (digit, pos) in digits.into_iter().zip(positions) {
            if let Some(slot) = out.get_mut(pos) {
                *slot = digit;
            }
        }
        Ok(Self(out))
    }
}

macro_rules! code_traits {
    ($($ty:ident),*) => {$(
        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl fmt::Debug for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($ty), self.as_str())
            }
        }

        impl Serialize for $ty {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $ty {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    )*};
}
code_traits!(Isrc, Iswc);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn isrc_forms() {
        for ok in [
            "USGF19942501",
            "usgf19942501",
            " US-GF1-99-42501 ",
            "GBAYE0601498",
        ] {
            assert!(ok.parse::<Isrc>().is_ok(), "{ok}");
        }
        for bad in [
            "",
            "USGF1994250",
            "USGF199425011",
            "1SGF19942501",
            "US_F19942501",
            "USGF1994250X",
            "USGF19942501é",
        ] {
            assert!(bad.parse::<Isrc>().is_err(), "{bad}");
        }
        let i: Isrc = "usgf19942501".parse().unwrap();
        assert_eq!(i.to_string(), "USGF19942501");
        assert_eq!(format!("{i:?}"), "Isrc(USGF19942501)");
        assert_eq!(serde_json::to_string(&i).unwrap(), r#""USGF19942501""#);
    }

    #[test]
    fn iswc_forms() {
        for ok in ["T-345.246.800-1", "T3452468001", "t-345246800-1"] {
            assert_eq!(
                ok.parse::<Iswc>().unwrap().as_str(),
                "T-345.246.800-1",
                "{ok}"
            );
        }
        for bad in [
            "",
            "3452468001",
            "T345246800",
            "T34524680012",
            "T-345.246.80a-1",
            "X3452468001",
        ] {
            assert!(bad.parse::<Iswc>().is_err(), "{bad}");
        }
        let back: Iswc = serde_json::from_str(r#""T-010.475.727-8""#).unwrap();
        assert_eq!(back.to_string(), "T-010.475.727-8");
    }

    proptest::proptest! {
        #[test]
        fn never_panic(s in ".*") {
            let _ = s.parse::<Isrc>();
            let _ = s.parse::<Iswc>();
        }
    }
}
