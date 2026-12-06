//! Relationships between entities.

use std::collections::BTreeMap;
use std::fmt;

use serde::de::{self, DeserializeOwned, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{
    Area, Artist, Direction, Event, Genre, Instrument, Label, PartialDate, Place, Recording,
    Release, ReleaseGroup, Series, Url, Work,
};
use crate::ids::AnyMbid;

/// A relationship from the entity that holds it to a target entity.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Relation {
    /// Relationship type, e.g. `"member of band"` (`type`).
    pub type_name: String,
    /// MBID of the relationship type.
    pub type_id: Option<AnyMbid>,
    /// Direction, from the holding entity.
    pub direction: Direction,
    /// Begin date.
    pub begin: Option<PartialDate>,
    /// End date.
    pub end: Option<PartialDate>,
    /// Whether it has ended.
    pub ended: Option<bool>,
    /// Attributes, e.g. `["guitar", "lead vocals"]`.
    pub attributes: Vec<String>,
    /// Values of the attributes that carry one (e.g. `number`).
    pub attribute_values: BTreeMap<String, String>,
    /// Credited names of attributes (e.g. an instrument credited otherwise).
    pub attribute_credits: BTreeMap<String, String>,
    /// MBIDs of the attributes.
    pub attribute_ids: BTreeMap<String, AnyMbid>,
    /// Name under which the holding entity is credited.
    pub source_credit: Option<String>,
    /// Name under which the target is credited.
    pub target_credit: Option<String>,
    /// Position in an ordered relationship (series, parts).
    pub ordering_key: Option<u32>,
    /// The target.
    pub target: RelationTarget,
}

/// Target of a relationship: the 13 entity types, or a type unknown to this
/// version of the crate (kept verbatim).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum RelationTarget {
    /// Area.
    Area(Box<Area>),
    /// Artist.
    Artist(Box<Artist>),
    /// Event.
    Event(Box<Event>),
    /// Genre.
    Genre(Box<Genre>),
    /// Instrument.
    Instrument(Box<Instrument>),
    /// Label.
    Label(Box<Label>),
    /// Place.
    Place(Box<Place>),
    /// Recording.
    Recording(Box<Recording>),
    /// Release.
    Release(Box<Release>),
    /// Release group (`release_group` in the API).
    ReleaseGroup(Box<ReleaseGroup>),
    /// Series.
    Series(Box<Series>),
    /// URL.
    Url(Box<Url>),
    /// Work.
    Work(Box<Work>),
    /// A target type unknown to this version of the crate.
    Unknown {
        /// `target-type` as sent.
        target_type: String,
        /// The target object, if any.
        raw: Option<serde_json::Value>,
    },
}

/// Target types, as sent in `target-type` (also the key of the target).
const TARGET_TYPES: [&str; 13] = [
    "area",
    "artist",
    "event",
    "genre",
    "instrument",
    "label",
    "place",
    "recording",
    "release",
    "release_group",
    "series",
    "url",
    "work",
];

impl RelationTarget {
    /// `target-type` of this target.
    #[must_use]
    pub fn target_type(&self) -> &str {
        match self {
            Self::Area(_) => "area",
            Self::Artist(_) => "artist",
            Self::Event(_) => "event",
            Self::Genre(_) => "genre",
            Self::Instrument(_) => "instrument",
            Self::Label(_) => "label",
            Self::Place(_) => "place",
            Self::Recording(_) => "recording",
            Self::Release(_) => "release",
            Self::ReleaseGroup(_) => "release_group",
            Self::Series(_) => "series",
            Self::Url(_) => "url",
            Self::Work(_) => "work",
            Self::Unknown { target_type, .. } => target_type,
        }
    }

    /// MBID of the target, whatever its type.
    #[must_use]
    pub fn id(&self) -> Option<AnyMbid> {
        Some(match self {
            Self::Area(t) => t.id.erase(),
            Self::Artist(t) => t.id.erase(),
            Self::Event(t) => t.id.erase(),
            Self::Genre(t) => t.id.erase(),
            Self::Instrument(t) => t.id.erase(),
            Self::Label(t) => t.id.erase(),
            Self::Place(t) => t.id.erase(),
            Self::Recording(t) => t.id.erase(),
            Self::Release(t) => t.id.erase(),
            Self::ReleaseGroup(t) => t.id.erase(),
            Self::Series(t) => t.id.erase(),
            Self::Url(t) => t.id.erase(),
            Self::Work(t) => t.id.erase(),
            Self::Unknown { raw, .. } => {
                return raw
                    .as_ref()
                    .and_then(|r| r.get("id"))
                    .and_then(serde_json::Value::as_str)
                    .and_then(|s| s.parse().ok());
            }
        })
    }

    fn from_value(target_type: String, raw: Option<serde_json::Value>) -> Result<Self, String> {
        // The error of a visitor cannot carry a source: the message keeps
        // the path inside the target, e.g. `artist.name: invalid type…`.
        fn boxed<T: DeserializeOwned>(
            key: &str,
            raw: Option<serde_json::Value>,
        ) -> Result<Box<T>, String> {
            let raw = raw.ok_or("missing relationship target")?;
            serde_path_to_error::deserialize(raw)
                .map(Box::new)
                .map_err(|e| match e.path().to_string().as_str() {
                    "." => format!("{key}: {}", e.inner()),
                    path => format!("{key}.{path}: {}", e.inner()),
                })
        }
        let key = target_type.as_str();
        Ok(match key {
            "area" => Self::Area(boxed(key, raw)?),
            "artist" => Self::Artist(boxed(key, raw)?),
            "event" => Self::Event(boxed(key, raw)?),
            "genre" => Self::Genre(boxed(key, raw)?),
            "instrument" => Self::Instrument(boxed(key, raw)?),
            "label" => Self::Label(boxed(key, raw)?),
            "place" => Self::Place(boxed(key, raw)?),
            "recording" => Self::Recording(boxed(key, raw)?),
            "release" => Self::Release(boxed(key, raw)?),
            "release_group" => Self::ReleaseGroup(boxed(key, raw)?),
            "series" => Self::Series(boxed(key, raw)?),
            "url" => Self::Url(boxed(key, raw)?),
            "work" => Self::Work(boxed(key, raw)?),
            _ => Self::Unknown { target_type, raw },
        })
    }

    fn serialize_value<M: SerializeMap>(&self, map: &mut M) -> Result<(), M::Error> {
        let key = self.target_type();
        match self {
            Self::Area(t) => map.serialize_entry(key, t),
            Self::Artist(t) => map.serialize_entry(key, t),
            Self::Event(t) => map.serialize_entry(key, t),
            Self::Genre(t) => map.serialize_entry(key, t),
            Self::Instrument(t) => map.serialize_entry(key, t),
            Self::Label(t) => map.serialize_entry(key, t),
            Self::Place(t) => map.serialize_entry(key, t),
            Self::Recording(t) => map.serialize_entry(key, t),
            Self::Release(t) => map.serialize_entry(key, t),
            Self::ReleaseGroup(t) => map.serialize_entry(key, t),
            Self::Series(t) => map.serialize_entry(key, t),
            Self::Url(t) => map.serialize_entry(key, t),
            Self::Work(t) => map.serialize_entry(key, t),
            Self::Unknown { raw: Some(raw), .. } => map.serialize_entry(key, raw),
            Self::Unknown { raw: None, .. } => Ok(()),
        }
    }
}

impl Relation {
    /// The targets of `relations` that are URLs, e.g. official sites.
    pub fn urls(relations: &[Self]) -> impl Iterator<Item = (&Self, &Url)> {
        relations.iter().filter_map(|r| match &r.target {
            RelationTarget::Url(u) => Some((r, u.as_ref())),
            _ => None,
        })
    }
}

fn non_empty(s: Option<String>) -> Option<String> {
    s.filter(|s| !s.is_empty())
}

impl<'de> Deserialize<'de> for Relation {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct RelationVisitor;
        impl<'de> Visitor<'de> for RelationVisitor {
            type Value = Relation;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a relationship")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Relation, A::Error> {
                let mut type_name = None;
                let mut type_id = None;
                let mut direction = None;
                let mut begin: Option<String> = None;
                let mut end: Option<String> = None;
                let mut ended = None;
                let mut attributes = None;
                let mut attribute_values = None;
                let mut attribute_credits = None;
                let mut attribute_ids = None;
                let mut source_credit = None;
                let mut target_credit = None;
                let mut ordering_key = None;
                let mut target_type: Option<String> = None;
                // Only the objects that may be the target are buffered.
                let mut candidates: Vec<(String, serde_json::Value)> = Vec::new();
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "type" => type_name = Some(map.next_value()?),
                        "type-id" => type_id = map.next_value()?,
                        "direction" => direction = Some(map.next_value()?),
                        "begin" => begin = map.next_value()?,
                        "end" => end = map.next_value()?,
                        "ended" => ended = map.next_value()?,
                        "attributes" => attributes = map.next_value()?,
                        "attribute-values" => attribute_values = map.next_value()?,
                        "attribute-credits" => attribute_credits = map.next_value()?,
                        "attribute-ids" => attribute_ids = map.next_value()?,
                        "source-credit" => source_credit = map.next_value()?,
                        "target-credit" => target_credit = map.next_value()?,
                        "ordering-key" => ordering_key = map.next_value()?,
                        "target-type" => target_type = Some(map.next_value()?),
                        k if TARGET_TYPES.contains(&k) || target_type.as_deref() == Some(k) => {
                            let v: serde_json::Value = map.next_value()?;
                            if !v.is_null() {
                                candidates.push((key, v));
                            }
                        }
                        _ if target_type.is_some() => {
                            // Unknown field: skipped, and visible to
                            // `serde_ignored` in the drift detection.
                            map.next_value::<IgnoredAny>()?;
                        }
                        _ => {
                            // `target-type` not seen yet: an unknown key may be
                            // the target of an unknown type. Keep objects.
                            let v: serde_json::Value = map.next_value()?;
                            if v.is_object() {
                                candidates.push((key, v));
                            }
                        }
                    }
                }
                // Search results omit `target-type`: the key of the one
                // known target object names it.
                let target_type = match target_type {
                    Some(t) => t,
                    None => candidates
                        .iter()
                        .find(|(k, _)| TARGET_TYPES.contains(&k.as_str()))
                        .map(|(k, _)| k.clone())
                        .ok_or_else(|| de::Error::missing_field("target-type"))?,
                };
                let raw = candidates
                    .into_iter()
                    .find(|(k, _)| *k == target_type)
                    .map(|(_, v)| v);
                let target =
                    RelationTarget::from_value(target_type, raw).map_err(de::Error::custom)?;
                let date = |s: Option<String>| {
                    non_empty(s).map(|s| s.parse().unwrap_or_else(|never| match never {}))
                };
                Ok(Relation {
                    type_name: type_name.ok_or_else(|| de::Error::missing_field("type"))?,
                    type_id,
                    direction: direction.ok_or_else(|| de::Error::missing_field("direction"))?,
                    begin: date(begin),
                    end: date(end),
                    ended,
                    attributes: attributes.unwrap_or_default(),
                    attribute_values: attribute_values.unwrap_or_default(),
                    attribute_credits: attribute_credits.unwrap_or_default(),
                    attribute_ids: attribute_ids.unwrap_or_default(),
                    source_credit: non_empty(source_credit),
                    target_credit: non_empty(target_credit),
                    ordering_key,
                    target,
                })
            }
        }
        d.deserialize_map(RelationVisitor)
    }
}

/// `relations`, or the `relation-list` of search results (a list of
/// `{"relations": [...]}` groups), flattened into one list.
pub(crate) fn relations_or_groups<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<Vec<Relation>>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Item {
        Group { relations: Vec<Relation> },
        One(Box<Relation>),
    }
    let items: Option<Vec<Item>> = Option::deserialize(d)?;
    Ok(items.map(|items| {
        items
            .into_iter()
            .flat_map(|item| match item {
                Item::Group { relations } => relations,
                Item::One(r) => vec![*r],
            })
            .collect()
    }))
}

impl Serialize for Relation {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(None)?;
        map.serialize_entry("type", &self.type_name)?;
        if let Some(id) = &self.type_id {
            map.serialize_entry("type-id", id)?;
        }
        map.serialize_entry("direction", &self.direction)?;
        if let Some(b) = &self.begin {
            map.serialize_entry("begin", b)?;
        }
        if let Some(e) = &self.end {
            map.serialize_entry("end", e)?;
        }
        if let Some(e) = &self.ended {
            map.serialize_entry("ended", e)?;
        }
        map.serialize_entry("attributes", &self.attributes)?;
        map.serialize_entry("attribute-values", &self.attribute_values)?;
        map.serialize_entry("attribute-credits", &self.attribute_credits)?;
        map.serialize_entry("attribute-ids", &self.attribute_ids)?;
        if let Some(c) = &self.source_credit {
            map.serialize_entry("source-credit", c)?;
        }
        if let Some(c) = &self.target_credit {
            map.serialize_entry("target-credit", c)?;
        }
        if let Some(k) = &self.ordering_key {
            map.serialize_entry("ordering-key", k)?;
        }
        map.serialize_entry("target-type", self.target.target_type())?;
        self.target.serialize_value(&mut map)?;
        map.end()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn target_after_target_type_or_before_it() {
        for json in [
            r#"{"type":"official homepage","direction":"forward","target-type":"url",
                "url":{"id":"00000000-0000-4000-8000-000000000001","resource":"https://x.org"}}"#,
            r#"{"url":{"id":"00000000-0000-4000-8000-000000000001","resource":"https://x.org"},
                "type":"official homepage","direction":"forward","target-type":"url"}"#,
        ] {
            let r: Relation = serde_json::from_str(json).unwrap();
            assert!(matches!(&r.target, RelationTarget::Url(u) if u.resource == "https://x.org"));
            assert_eq!(r.source_credit, None);
            let again: Relation =
                serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
            assert_eq!(again, r);
        }
    }

    #[test]
    fn target_errors_keep_the_inner_path() {
        let json = r#"{"type":"performer","direction":"backward","target-type":"artist",
            "artist":{"id":"00000000-0000-4000-8000-000000000001","name":7}}"#;
        let err = serde_json::from_str::<Relation>(json)
            .unwrap_err()
            .to_string();
        assert!(err.starts_with("artist.name: invalid type"), "{err}");
    }

    /// Search results: no `target-type`, the target's key names it.
    #[test]
    fn target_type_is_inferred_from_the_key() {
        let r: Relation = serde_json::from_str(
            r#"{"artist": {"id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da", "name": "Nirvana",
                           "sort-name": "Nirvana"},
                "direction": "backward", "type": "main performer",
                "type-id": "936c7c95-3156-3889-a062-8a0cd57f8946"}"#,
        )
        .unwrap();
        assert_eq!(r.target.target_type(), "artist");
        assert!(matches!(r.target, RelationTarget::Artist(_)));
        // Without any known key, still an error.
        assert!(
            serde_json::from_str::<Relation>(r#"{"direction": "forward", "type": "x"}"#).is_err()
        );
    }

    #[test]
    fn unknown_target_type_is_kept() {
        let r: Relation = serde_json::from_str(
            r#"{"type":"x","direction":"backward","target-type":"spaceship",
                "spaceship":{"id":"00000000-0000-4000-8000-000000000009","name":"N"}}"#,
        )
        .unwrap();
        assert_eq!(r.target.target_type(), "spaceship");
        assert_eq!(
            r.target.id().unwrap().to_string(),
            "00000000-0000-4000-8000-000000000009"
        );
        let again: Relation = serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
        assert_eq!(again, r);
    }

    /// Every known target type decodes to its variant, names itself, gives
    /// its MBID and serialises back to the same relation.
    #[test]
    fn every_target_type_round_trips() {
        const ID: &str = "00000000-0000-4000-8000-000000000001";
        for key in TARGET_TYPES {
            let json = format!(
                r#"{{"type":"x","direction":"forward","target-type":"{key}",
                    "{key}":{{"id":"{ID}","name":"N","title":"T","sort-name":"N",
                    "resource":"https://x.org/"}}}}"#
            );
            let r: Relation = serde_json::from_str(&json)
                .map_err(|e| format!("{key}: {e}"))
                .unwrap();
            assert_eq!(r.target.target_type(), key);
            assert!(!matches!(r.target, RelationTarget::Unknown { .. }), "{key}");
            assert_eq!(r.target.id().unwrap().to_string(), ID, "{key}");
            let again: Relation =
                serde_json::from_str(&serde_json::to_string(&r).unwrap()).unwrap();
            assert_eq!(again, r, "{key}");
        }
    }

    #[test]
    fn urls_keeps_the_url_targets() {
        let relations: Vec<Relation> = serde_json::from_str(
            r#"[{"type":"official homepage","direction":"forward","target-type":"url",
                 "url":{"id":"00000000-0000-4000-8000-000000000001","resource":"https://x.org/"}},
                {"type":"member of band","direction":"backward","target-type":"artist",
                 "artist":{"id":"00000000-0000-4000-8000-000000000002","name":"A",
                           "sort-name":"A"}},
                {"type":"discogs","direction":"forward","target-type":"url",
                 "url":{"id":"00000000-0000-4000-8000-000000000003","resource":"https://y.org/"}}]"#,
        )
        .unwrap();
        let urls: Vec<_> = Relation::urls(&relations)
            .map(|(r, u)| (r.type_name.as_str(), u.resource.as_str()))
            .collect();
        assert_eq!(
            urls,
            [
                ("official homepage", "https://x.org/"),
                ("discogs", "https://y.org/")
            ]
        );
    }

    /// Before `target-type`, an unknown object may be the target of an
    /// unknown type and is kept; other unknown fields are skipped, before
    /// or after it.
    #[test]
    fn unknown_fields_around_the_target_type() {
        let r: Relation = serde_json::from_str(
            r#"{"spaceship":{"id":"00000000-0000-4000-8000-000000000009"},"colour":"red",
                "type":"x","direction":"forward","target-type":"spaceship","shape":"round"}"#,
        )
        .unwrap();
        assert_eq!(r.target.target_type(), "spaceship");
        assert_eq!(
            r.target.id().unwrap().to_string(),
            "00000000-0000-4000-8000-000000000009"
        );
        // An unknown type without its target: no MBID, and nothing to
        // serialise for it.
        let r: Relation =
            serde_json::from_str(r#"{"type":"x","direction":"forward","target-type":"spaceship"}"#)
                .unwrap();
        assert_eq!(r.target.target_type(), "spaceship");
        assert_eq!(r.target.id(), None);
        let json = serde_json::to_value(&r).unwrap();
        assert!(json.get("spaceship").is_none(), "{json}");
    }

    /// A target that is not an object: the error names its key.
    #[test]
    fn a_malformed_target_is_named() {
        let err = serde_json::from_str::<Relation>(
            r#"{"type":"x","direction":"forward","target-type":"artist","artist":7}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(err.starts_with("artist: invalid type"), "{err}");
    }
}
