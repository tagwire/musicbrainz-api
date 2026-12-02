//! Name of a MusicBrainz editor (user account).

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::InvalidId;

/// Name of a MusicBrainz editor, e.g. to list their collections.
///
/// Editors are identified by name, not by MBID. Checked when built: not
/// empty, no surrounding spaces, no control characters.
///
/// ```
/// use musicbrainz_api::ids::EditorName;
///
/// let editor: EditorName = "Some Editor".parse()?;
/// assert_eq!(editor.as_str(), "Some Editor");
/// assert!(" ".parse::<EditorName>().is_err());
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EditorName(String);

impl EditorName {
    /// The name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl FromStr for EditorName {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let invalid = |reason: &str| Err(InvalidId::new("editor name", reason.to_owned()));
        if s.trim().is_empty() {
            return invalid("empty");
        }
        if s.trim() != s {
            return invalid("leading or trailing spaces");
        }
        if s.chars().any(char::is_control) {
            return invalid("control characters");
        }
        Ok(Self(s.to_owned()))
    }
}

impl TryFrom<String> for EditorName {
    type Error = InvalidId;

    fn try_from(s: String) -> Result<Self, InvalidId> {
        s.parse()
    }
}

impl TryFrom<&str> for EditorName {
    type Error = InvalidId;

    fn try_from(s: &str) -> Result<Self, InvalidId> {
        s.parse()
    }
}

impl fmt::Display for EditorName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Debug for EditorName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "EditorName({:?})", self.0)
    }
}

impl Serialize for EditorName {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for EditorName {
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
    fn names() {
        for ok in ["a", "Some Editor", "名前", "x/y"] {
            assert_eq!(ok.parse::<EditorName>().unwrap().as_str(), ok);
        }
        for bad in ["", " ", " a", "a ", "a\nb", "a\u{0}"] {
            assert!(bad.parse::<EditorName>().is_err(), "{bad:?}");
        }
        let e: EditorName = serde_json::from_str(r#""Some Editor""#).unwrap();
        assert_eq!(serde_json::to_string(&e).unwrap(), r#""Some Editor""#);
        assert!(serde_json::from_str::<EditorName>(r#""""#).is_err());
    }

    proptest::proptest! {
        #[test]
        fn never_panic(s in ".*") {
            let _ = s.parse::<EditorName>();
        }
    }
}
