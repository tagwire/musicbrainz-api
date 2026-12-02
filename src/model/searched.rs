//! Search-only results: annotations and tags have no lookup of their own.
//!
//! Both carry CC BY-NC-SA data (ADR-015): their fixtures stay local.

use serde::{Deserialize, Serialize};

use super::de::empty_as_none;
use crate::ids::AnyMbid;

/// An annotation found by search: the text attached to an entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Annotation {
    /// Kind of the annotated entity, e.g. `"artist"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// MBID of the annotated entity.
    pub entity: AnyMbid,
    /// Name of the annotated entity.
    pub name: String,
    /// The annotation.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub text: Option<String>,
}

/// A tag name found by search.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TagName {
    /// The tag.
    pub name: String,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn decode() {
        let a: Annotation = serde_json::from_str(
            r#"{"type": "artist", "entity": "5b11f4ce-a62d-471e-81fc-a69a8278c7da",
                "name": "Nirvana", "text": "Some text."}"#,
        )
        .unwrap();
        assert_eq!(
            (a.kind.as_str(), a.text.as_deref()),
            ("artist", Some("Some text."))
        );
        let t: TagName = serde_json::from_str(r#"{"name": "grunge"}"#).unwrap();
        assert_eq!(t.name, "grunge");
    }
}
