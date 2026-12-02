//! Typed ISO codes (M5): compact, not 400-variant enums.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::ids::InvalidId;

/// Declares a code made of `N` ASCII letters, stored normalised.
macro_rules! code {
    ($(#[$meta:meta])* $name:ident, $len:literal, $what:literal, $upper:literal) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name([u8; $len]);

        impl $name {
            /// The code as a string.
            #[must_use]
            pub fn as_str(&self) -> &str {
                // Only ASCII letters are ever stored.
                std::str::from_utf8(&self.0).unwrap_or_default()
            }
        }

        impl FromStr for $name {
            type Err = InvalidId;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                let bytes: [u8; $len] = s
                    .as_bytes()
                    .try_into()
                    .map_err(|_| InvalidId::new($what, format!("`{s}` is not {} letters", $len)))?;
                if !bytes.iter().all(u8::is_ascii_alphabetic) {
                    return Err(InvalidId::new($what, format!("`{s}` is not {} letters", $len)));
                }
                Ok(Self(bytes.map(|b| if $upper { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() })))
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.as_str())
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
                s.parse().map_err(serde::de::Error::custom)
            }
        }
    };
}

code!(
    /// ISO 3166-1 alpha-2 country code, plus MusicBrainz's `XW` (worldwide)
    /// and `XE` (Europe).
    CountryCode,
    2,
    "country code",
    true
);
code!(
    /// ISO 639-3 language code.
    LanguageCode,
    3,
    "language code",
    false
);

/// ISO 15924 script code, e.g. `Latn`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScriptCode([u8; 4]);

impl ScriptCode {
    /// The code as a string.
    #[must_use]
    pub fn as_str(&self) -> &str {
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl FromStr for ScriptCode {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let invalid = || InvalidId::new("script code", format!("`{s}` is not 4 letters"));
        let bytes: [u8; 4] = s.as_bytes().try_into().map_err(|_| invalid())?;
        if !bytes.iter().all(u8::is_ascii_alphabetic) {
            return Err(invalid());
        }
        let mut out = bytes.map(|b| b.to_ascii_lowercase());
        if let Some(first) = out.first_mut() {
            *first = first.to_ascii_uppercase();
        }
        Ok(Self(out))
    }
}

impl fmt::Display for ScriptCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for ScriptCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScriptCode({})", self.as_str())
    }
}

impl Serialize for ScriptCode {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ScriptCode {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn codes_are_validated_and_normalised() {
        assert_eq!("us".parse::<CountryCode>().unwrap().as_str(), "US");
        assert_eq!("XW".parse::<CountryCode>().unwrap().as_str(), "XW");
        assert_eq!("ENG".parse::<LanguageCode>().unwrap().as_str(), "eng");
        assert_eq!("latn".parse::<ScriptCode>().unwrap().as_str(), "Latn");
        assert!("USA".parse::<CountryCode>().is_err());
        assert!("1x".parse::<CountryCode>().is_err());
        assert!("é".parse::<CountryCode>().is_err());
    }
}
