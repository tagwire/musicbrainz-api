//! Entities reached through relationships, as far as phase 1 needs them:
//! work, URL, place, event, series, instrument. Their complete models,
//! lookups and browses arrive in phase 2.

use serde::{Deserialize, Serialize};

use super::common::{Alias, LifeSpan};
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Url {
    /// MBID.
    pub id: Mbid<Url>,
    /// The URL itself.
    pub resource: String,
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
}
mbid_kind!(Event, "event");

/// A series: catalogue, tour, festival editions…
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}
mbid_kind!(Series, "series");

/// A musical instrument.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
}
mbid_kind!(Instrument, "instrument");
