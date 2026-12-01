//! Hand-written (de)serialisers (M12), kept in one place and fuzzed.

use std::borrow::Cow;
use std::fmt::Display;
use std::str::FromStr;

use std::time::Duration;

use serde::{Deserialize, Deserializer, Serializer};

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

/// `length` in milliseconds (M7). `null` or missing becomes `None`.
pub(crate) fn opt_millis<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Duration>, D::Error> {
    Ok(Option::<u64>::deserialize(d)?.map(Duration::from_millis))
}

/// Inverse of [`opt_millis`].
#[expect(
    clippy::ref_option,
    reason = "signature imposed by serde's serialize_with"
)]
pub(crate) fn ser_opt_millis<S: Serializer>(v: &Option<Duration>, s: S) -> Result<S::Ok, S::Error> {
    match v {
        Some(d) => s.serialize_u64(u64::try_from(d.as_millis()).unwrap_or(u64::MAX)),
        None => s.serialize_none(),
    }
}

/// A number sent either as a JSON number or as a string (search `score`,
/// place coordinates). An invalid value becomes `None`.
pub(crate) fn lenient_number<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum NumOrStr {
        Num(serde_json::Number),
        Str(String),
    }
    Ok(match Option::<NumOrStr>::deserialize(d)? {
        Some(NumOrStr::Num(n)) => n.to_string().parse().ok(),
        Some(NumOrStr::Str(s)) => s.trim().parse().ok(),
        None => None,
    })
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
