//! User collections (read only).

use serde::{Deserialize, Serialize};

use super::{CollectionEntityType, CollectionType};
use crate::ids::{AnyMbid, EditorName, Mbid, mbid::mbid_kind};

/// A user collection: its description, not its content.
///
/// The content is browsed like any linked entity, e.g.
/// `client.browse::<Release>().by(collection_id)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "RawCollection", into = "RawCollection")]
#[non_exhaustive]
pub struct Collection {
    /// MBID.
    pub id: Mbid<Collection>,
    /// Name.
    pub name: String,
    /// Owner.
    pub editor: EditorName,
    /// Kind of entity held.
    pub entity_type: CollectionEntityType,
    /// Collection type (`type`).
    pub kind: Option<CollectionType>,
    /// MBID of the collection type.
    pub type_id: Option<AnyMbid>,
    /// Number of entities held (the `<entity>-count` key).
    pub item_count: u32,
}
mbid_kind!(Collection, "collection");

/// The wire form: one count key per entity type, e.g. `release-count`.
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
struct RawCollection {
    id: Mbid<Collection>,
    name: String,
    editor: EditorName,
    entity_type: CollectionEntityType,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    kind: Option<CollectionType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    type_id: Option<AnyMbid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    area_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    artist_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    event_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    genre_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    instrument_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    label_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    place_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    recording_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    release_group_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    series_count: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    work_count: Option<u32>,
}

impl RawCollection {
    /// The count field of an entity type (`None` for an unknown type).
    fn count_of(&mut self, t: &CollectionEntityType) -> Option<&mut Option<u32>> {
        use CollectionEntityType as T;
        Some(match t {
            T::Area => &mut self.area_count,
            T::Artist => &mut self.artist_count,
            T::Event => &mut self.event_count,
            T::Genre => &mut self.genre_count,
            T::Instrument => &mut self.instrument_count,
            T::Label => &mut self.label_count,
            T::Place => &mut self.place_count,
            T::Recording => &mut self.recording_count,
            T::Release => &mut self.release_count,
            T::ReleaseGroup => &mut self.release_group_count,
            T::Series => &mut self.series_count,
            T::Work => &mut self.work_count,
            T::Unknown(_) => return None,
        })
    }
}

impl From<RawCollection> for Collection {
    fn from(mut raw: RawCollection) -> Self {
        let entity_type = raw.entity_type.clone();
        let item_count = raw
            .count_of(&entity_type)
            .and_then(|c| *c)
            .unwrap_or_default();
        Self {
            id: raw.id,
            name: raw.name,
            editor: raw.editor,
            entity_type,
            kind: raw.kind,
            type_id: raw.type_id,
            item_count,
        }
    }
}

impl From<Collection> for RawCollection {
    fn from(c: Collection) -> Self {
        let mut raw = Self {
            id: c.id,
            name: c.name,
            editor: c.editor,
            entity_type: c.entity_type.clone(),
            kind: c.kind,
            type_id: c.type_id,
            area_count: None,
            artist_count: None,
            event_count: None,
            genre_count: None,
            instrument_count: None,
            label_count: None,
            place_count: None,
            recording_count: None,
            release_count: None,
            release_group_count: None,
            series_count: None,
            work_count: None,
        };
        if let Some(count) = raw.count_of(&c.entity_type) {
            *count = Some(c.item_count);
        }
        raw
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn the_count_key_follows_the_entity_type() {
        // Shape recorded from the live server; names made up.
        let json = r#"{"id": "00000000-0000-4000-8000-000000000001",
            "name": "Shelf", "editor": "Some Editor",
            "entity-type": "release_group", "type": "Release group collection",
            "type-id": "8b6a6897-2ab8-3e18-84ae-e4b7b3791d65",
            "release-group-count": 216}"#;
        let c: Collection = serde_json::from_str(json).unwrap();
        assert_eq!(c.entity_type, CollectionEntityType::ReleaseGroup);
        assert_eq!(c.kind, Some(CollectionType::ReleaseGroupCollection));
        assert_eq!(c.item_count, 216);
        let back = serde_json::to_value(&c).unwrap();
        assert_eq!(
            back,
            serde_json::from_str::<serde_json::Value>(json).unwrap()
        );

        // A new entity type is kept; its count is unknown.
        let odd: Collection = serde_json::from_str(
            r#"{"id": "00000000-0000-4000-8000-000000000001", "name": "N",
                "editor": "E", "entity-type": "mood", "mood-count": 3}"#,
        )
        .unwrap();
        assert_eq!(
            odd.entity_type,
            CollectionEntityType::Unknown("mood".to_owned())
        );
        assert_eq!(odd.item_count, 0);
    }

    /// `inc=collections` / `inc=user-collections` on a release lookup, in
    /// the shape of `musicbrainz-server`'s own web service tests
    /// (`JSON/LookupRelease.pm`); names made up.
    #[test]
    fn a_release_lists_the_collections_that_hold_it() {
        let json = r#"{"id": "00000000-0000-4000-8000-000000000002",
            "title": "Example Album",
            "collections": [{"id": "00000000-0000-4000-8000-000000000001",
                "name": "Private shelf", "description": "", "editor": "Some Editor",
                "type": "Release", "type-id": "d94659b2-4ce5-3a98-b4b8-da1131cf33ee",
                "entity-type": "release", "release-count": 1}]}"#;
        let r: crate::model::Release = serde_json::from_str(json).unwrap();
        let held = r.collections.unwrap();
        assert_eq!(held.len(), 1);
        let c = held.first().unwrap();
        assert_eq!(c.name, "Private shelf");
        assert_eq!(c.editor.as_str(), "Some Editor");
        assert_eq!(c.entity_type, CollectionEntityType::Release);
        assert_eq!(c.item_count, 1);

        // Without the include, the key is absent.
        let bare: crate::model::Release =
            serde_json::from_str(r#"{"id": "00000000-0000-4000-8000-000000000002", "title": "T"}"#)
                .unwrap();
        assert_eq!(bare.collections, None);
    }
}
