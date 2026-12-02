//! Work, URL, place, event, series, instrument: reached through
//! relationships, and looked up directly since phase 2.

use serde::{Deserialize, Serialize};

use super::common::{Alias, GenreTag, LifeSpan, Rating, Tag, UserGenre, UserRating, UserTag};
use super::de::{empty_as_none, lenient_number};
use super::{
    Area, EventType, InstrumentType, LanguageCode, PlaceType, Relation, SeriesType, WorkType,
};
use crate::ids::{AnyMbid, Mbid, mbid::mbid_kind};

/// A work: a distinct intellectual or artistic creation (song, symphony…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Work {
    /// MBID.
    pub id: Mbid<Work>,
    /// Title.
    pub title: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Work type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<WorkType>,
    /// MBID of the work type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Main language of the lyrics.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub language: Option<LanguageCode>,
    /// Languages of the lyrics.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub languages: Option<Vec<LanguageCode>>,
    /// ISWCs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub iswcs: Option<Vec<String>>,
    /// Attributes (key, catalogue numbers…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attributes: Option<Vec<WorkAttribute>>,
    /// Aliases.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Relationships.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Average rating (`inc=ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// The authenticated user's own rating (`inc=user-ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<UserRating>,
}
mbid_kind!(Work, "work");

/// An attribute of a work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct WorkAttribute {
    /// Attribute type, e.g. `"Key"`.
    #[serde(rename = "type")]
    pub kind: String,
    /// MBID of the attribute type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Value.
    pub value: String,
    /// MBID of the value, for controlled values.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value_id: Option<AnyMbid>,
}

/// A URL known to MusicBrainz.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Url {
    /// MBID.
    pub id: Mbid<Url>,
    /// The URL itself.
    pub resource: String,
    /// Relationships (`inc=*-rels`; `relation-list` in search results).
    #[serde(
        default,
        alias = "relation-list",
        deserialize_with = "super::relation::relations_or_groups",
        skip_serializing_if = "Option::is_none"
    )]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Url, "url");

/// Geographic coordinates of a place.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Coordinates {
    /// Latitude, in degrees (number or string in the API).
    #[serde(default, deserialize_with = "lenient_number")]
    pub latitude: Option<f64>,
    /// Longitude, in degrees (number or string in the API).
    #[serde(default, deserialize_with = "lenient_number")]
    pub longitude: Option<f64>,
}

/// A place: studio, venue, pressing plant…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Place {
    /// MBID.
    pub id: Mbid<Place>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Place type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PlaceType>,
    /// MBID of the place type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Postal address.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub address: Option<String>,
    /// Area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// Coordinates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinates: Option<Coordinates>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Place, "place");

/// An event: concert, festival…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Event {
    /// MBID.
    pub id: Mbid<Event>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Event type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<EventType>,
    /// MBID of the event type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Whether it was cancelled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled: Option<bool>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// Start time, e.g. `"20:00"`.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub time: Option<String>,
    /// Set list, in MusicBrainz's set list syntax.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub setlist: Option<String>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
    /// Average rating (`inc=ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// The authenticated user's own rating (`inc=user-ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<UserRating>,
}
mbid_kind!(Event, "event");

/// A series: catalogue, tour, festival editions…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Series {
    /// MBID.
    pub id: Mbid<Series>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Series type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<SeriesType>,
    /// MBID of the series type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Series, "series");

/// A musical instrument.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Instrument {
    /// MBID.
    pub id: Mbid<Instrument>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Instrument type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<InstrumentType>,
    /// MBID of the instrument type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Description.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub description: Option<String>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
    /// Average rating (`inc=ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// The authenticated user's own rating (`inc=user-ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<UserRating>,
}
mbid_kind!(Instrument, "instrument");

#[cfg(test)]
mod tests {
    //! Lookup responses of the phase 2 entities, hand-written: supplementary
    //! fields are CC BY-NC-SA data and never come from committed fixtures
    //! (ADR-015, option B).
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::super::{Area, Genre};
    use super::*;

    /// Decodes with no ignored field, and survives a round trip.
    fn decode<T>(json: &str) -> T
    where
        T: serde::de::DeserializeOwned + Serialize + PartialEq + std::fmt::Debug,
    {
        let mut ignored = vec![];
        let value: T =
            serde_ignored::deserialize(&mut serde_json::Deserializer::from_str(json), |path| {
                ignored.push(path.to_string());
            })
            .unwrap();
        assert!(ignored.is_empty(), "{ignored:?}");
        let again: T = serde_json::from_str(&serde_json::to_string(&value).unwrap()).unwrap();
        assert_eq!(again, value);
        value
    }

    const SUPPLEMENTARY: &str = r#"
        "aliases": [{"name": "Alias", "sort-name": "Alias", "locale": null, "primary": null,
                     "type": null, "type-id": null, "begin": null, "end": null, "ended": false}],
        "annotation": "Note.",
        "tags": [{"name": "live", "count": 1}],
        "genres": [{"id": "00000000-0000-4000-8000-0000000000aa", "name": "rock",
                    "disambiguation": "", "count": 1}],
        "relations": []"#;

    #[test]
    fn work_lookup() {
        let w: Work = decode(&format!(
            r#"{{"id": "9840e142-269d-3fa3-9805-041a9235c18a", "title": "Smells Like Teen Spirit",
               "disambiguation": "", "type": "Song",
               "type-id": "f061270a-2fd6-32f1-a641-f0f8676d14e6",
               "language": "eng", "languages": ["eng"], "iswcs": ["T-010.475.727-8"],
               "attributes": [{{"type": "Key", "type-id": "7526c19d-3be4-3420-b6cc-9fb6e49fa1a9",
                               "value": "F minor", "value-id": "ee1b4d0d-ba6c-3a43-8e5c-f34ed9e0d03f"}}],
               "rating": {{"value": 4.5, "votes-count": 2}}, {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(w.kind, Some(WorkType::Song));
        assert_eq!(w.attributes.as_ref().unwrap()[0].value, "F minor");
        assert_eq!(w.rating.unwrap().value, Some(4.5));
        assert_eq!(w.annotation.as_deref(), Some("Note."));
        assert_eq!(w.relations, Some(vec![]));
    }

    #[test]
    fn event_place_area_lookups() {
        let e: Event = decode(&format!(
            r#"{{"id": "00000000-0000-4000-8000-000000000002", "name": "Reading 1992",
               "disambiguation": "", "type": "Festival",
               "type-id": "b6ded574-b592-3f0e-b56e-5b5f06aa0678", "cancelled": false,
               "life-span": {{"begin": "1992-08-28", "end": "1992-08-30", "ended": true}},
               "time": "", "setlist": "",
               "rating": {{"value": null, "votes-count": 0}}, {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(e.kind, Some(EventType::Festival));
        assert_eq!((e.time, e.setlist), (None, None));
        let p: Place = decode(&format!(
            r#"{{"id": "00000000-0000-4000-8000-000000000003", "name": "Studio X",
               "disambiguation": "", "type": "Studio",
               "type-id": "05fa6a09-ec6f-3d1e-b4e8-34ecf3d7a6d6", "address": "1 Main St",
               "area": {{"id": "00000000-0000-4000-8000-000000000004", "name": "Seattle",
                         "sort-name": "Seattle", "disambiguation": "", "type": null,
                         "type-id": null}},
               "coordinates": {{"latitude": "47.6", "longitude": -122.3}},
               "life-span": {{"begin": null, "end": null, "ended": false}}, {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(p.coordinates.unwrap().latitude, Some(47.6));
        assert_eq!(p.area.as_ref().unwrap().name, "Seattle");
        let a: Area = decode(&format!(
            r#"{{"id": "00000000-0000-4000-8000-000000000004", "name": "Washington",
               "sort-name": "Washington", "disambiguation": "", "type": "Subdivision",
               "type-id": "fd3d44c5-80a1-3842-9745-2c4972d35afa",
               "iso-3166-2-codes": ["US-WA"],
               "life-span": {{"begin": null, "end": null, "ended": false}}, {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(a.iso_3166_2_codes, Some(vec!["US-WA".to_owned()]));
        assert_eq!(a.tags.as_ref().unwrap()[0].name, "live");
    }

    #[test]
    fn series_instrument_genre_url_lookups() {
        let s: Series = decode(&format!(
            r#"{{"id": "00000000-0000-4000-8000-000000000005", "name": "Peel Sessions",
               "disambiguation": "", "type": "Release series",
               "type-id": "52b90f1e-ff62-3bd0-b254-5d91ced5d757", {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(s.kind, Some(SeriesType::ReleaseSeries));
        let i: Instrument = decode(&format!(
            r#"{{"id": "00000000-0000-4000-8000-000000000006", "name": "guitar",
               "disambiguation": "", "type": "String instrument",
               "type-id": "cc00f97f-cf3d-3ae2-9110-a35ed7aa75c5",
               "description": "Plucked string instrument.",
               "rating": {{"value": 5, "votes-count": 1}}, {SUPPLEMENTARY}}}"#
        ));
        assert_eq!(i.kind, Some(InstrumentType::String));
        assert_eq!(i.rating.unwrap().value, Some(5.0));
        let g: Genre = decode(
            r#"{"id": "00000000-0000-4000-8000-000000000007", "name": "grunge",
               "disambiguation": "", "annotation": "",
               "aliases": [{"name": "Grunge", "sort-name": "Grunge", "locale": null,
                            "primary": null, "type": null, "type-id": null, "begin": null,
                            "end": null, "ended": false}]}"#,
        );
        assert_eq!((g.annotation, g.aliases.unwrap().len()), (None, 1));
        let u: Url = decode(
            r#"{"id": "00000000-0000-4000-8000-000000000008",
               "resource": "https://www.nirvana.com/", "relations": []}"#,
        );
        assert_eq!(u.relations, Some(vec![]));
        // Not requested: absent, not empty (M2).
        let bare: Url = decode(
            r#"{"id": "00000000-0000-4000-8000-000000000008", "resource": "https://x.org/"}"#,
        );
        assert_eq!(bare.relations, None);
    }
}
