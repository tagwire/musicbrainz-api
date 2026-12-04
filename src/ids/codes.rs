//! Standard codes: ISRC (recordings) and ISWC (works), used as lookup keys,
//! and GTIN (release barcodes), used by submissions.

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

/// Global Trade Item Number: the EAN or UPC barcode of a release, e.g.
/// `5099749534728`.
///
/// 8, 12, 13 or 14 digits with a valid check digit, as MusicBrainz requires
/// for a barcode submission; spaces and hyphens are ignored. EAN-2 and
/// EAN-5 add-ons are not part of a GTIN.
///
/// ```
/// use musicbrainz_api::ids::Gtin;
///
/// let ean: Gtin = "5 099749 534728".parse()?;
/// assert_eq!(ean.as_str(), "5099749534728");
/// assert!("5099749534729".parse::<Gtin>().is_err()); // wrong check digit
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Gtin {
    digits: [u8; 14],
    len: u8,
}

impl Gtin {
    /// The digits.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Only ASCII digits are ever stored.
        self.digits
            .get(..usize::from(self.len))
            .and_then(|d| std::str::from_utf8(d).ok())
            .unwrap_or_default()
    }
}

impl FromStr for Gtin {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let invalid = |why: &str| InvalidId::new("gtin", format!("`{s}` is not a GTIN: {why}"));
        let mut digits = [0u8; 14];
        let mut len = 0usize;
        for c in s.trim().chars().filter(|c| !matches!(c, '-' | ' ')) {
            if !c.is_ascii_digit() {
                return Err(invalid("digits only"));
            }
            let slot = digits
                .get_mut(len)
                .ok_or_else(|| invalid("8, 12, 13 or 14 digits"))?;
            *slot = u8::try_from(c).map_err(|_| invalid("digits only"))?;
            len = len.saturating_add(1);
        }
        if !matches!(len, 8 | 12 | 13 | 14) {
            return Err(invalid("8, 12, 13 or 14 digits"));
        }
        // Weights 3, 1, 3… from the digit before the check digit.
        let body = digits.get(..len).unwrap_or_default();
        let (check, rest) = body.split_last().ok_or_else(|| invalid("empty"))?;
        let sum = rest.iter().rev().enumerate().fold(0u32, |sum, (i, d)| {
            let weight = if i % 2 == 0 { 3 } else { 1 };
            sum.saturating_add(u32::from(d.saturating_sub(b'0')).saturating_mul(weight))
        });
        if 10u32.saturating_sub(sum % 10) % 10 != u32::from(check.saturating_sub(b'0')) {
            return Err(invalid("wrong check digit"));
        }
        Ok(Self {
            digits,
            len: u8::try_from(len).map_err(|_| invalid("too long"))?,
        })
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
code_traits!(Isrc, Iswc, Gtin);

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn gtin_forms() {
        for (input, digits) in [
            ("5099749534728", "5099749534728"), // EAN-13
            ("5 099749 534728", "5099749534728"),
            ("036000291452", "036000291452"),     // UPC-A
            ("96385074", "96385074"),             // EAN-8
            ("10012345678902", "10012345678902"), // GTIN-14
            ("0000000000000", "0000000000000"),
        ] {
            assert_eq!(input.parse::<Gtin>().unwrap().as_str(), digits, "{input}");
        }
        for bad in [
            "",
            "5099749534729",      // check digit
            "509974953472",       // 12 digits, wrong check digit
            "50997495347281",     // 14 digits, wrong check digit
            "5099749534728 12",   // EAN-2 add-on
            "509974953472812345", // EAN-5 add-on
            "1234567",
            "50997495347X8",
            "５099749534728",
        ] {
            assert!(bad.parse::<Gtin>().is_err(), "{bad}");
        }
        let g: Gtin = serde_json::from_str("\"036000291452\"").unwrap();
        assert_eq!(serde_json::to_string(&g).unwrap(), "\"036000291452\"");
    }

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
