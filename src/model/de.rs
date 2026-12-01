//! Hand-written (de)serialisers (M12), kept in one place and fuzzed.

use std::borrow::Cow;
use std::fmt::Display;
use std::str::FromStr;

use serde::{Deserialize, Deserializer};

/// `null`, a missing field and `""` all become `None` (M3).
pub(crate) fn empty_as_none<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
    T::Err: Display,
{
    match Option::<Cow<'de, str>>::deserialize(d)? {
        None => Ok(None),
        Some(s) if s.is_empty() => Ok(None),
        Some(s) => s.parse().map(Some).map_err(serde::de::Error::custom),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[derive(serde::Deserialize)]
    struct T {
        #[serde(default, deserialize_with = "empty_as_none")]
        s: Option<String>,
    }

    #[test]
    fn empty_null_and_missing_are_none() {
        for json in [r#"{"s":""}"#, r#"{"s":null}"#, "{}"] {
            assert_eq!(serde_json::from_str::<T>(json).unwrap().s, None);
        }
        assert_eq!(
            serde_json::from_str::<T>(r#"{"s":"x"}"#)
                .unwrap()
                .s
                .as_deref(),
            Some("x")
        );
    }
}
