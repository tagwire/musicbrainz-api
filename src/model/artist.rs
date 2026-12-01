//! Artist, and the partial models it embeds in phase 0 (Area, Genre).

use serde::{Deserialize, Serialize};

use super::common::{Alias, GenreTag, LifeSpan, Rating, Tag};
use super::de::empty_as_none;
use super::{AreaType, ArtistType, CountryCode, Gender};
use crate::ids::{AnyMbid, Mbid, mbid::mbid_kind};

/// An artist: person, group, orchestra, choir, character…
///
/// Fields that depend on an include are `None` when it was not requested,
/// and `Some(vec![])` when it was requested but is empty (M2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Artist {
    /// MBID.
    pub id: Mbid<Artist>,
    /// Name.
    pub name: String,
    /// Sort name, e.g. `Beatles, The`.
    pub sort_name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Artist type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ArtistType>,
    /// MBID of the artist type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Gender (persons only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<Gender>,
    /// MBID of the gender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender_id: Option<AnyMbid>,
    /// Country code of the main area.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub country: Option<CountryCode>,
    /// Main area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// Area where the artist began (birth, formation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub begin_area: Option<Area>,
    /// Area where the artist ended (death, dissolution).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_area: Option<Area>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// IPI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipis: Option<Vec<String>>,
    /// ISNI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isnis: Option<Vec<String>>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// Average rating (`inc=ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
}
mbid_kind!(Artist, "artist");

/// An area: country, subdivision, city…
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Area {
    /// MBID.
    pub id: Mbid<Area>,
    /// Name.
    pub name: String,
    /// Sort name.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub sort_name: Option<String>,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Area type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AreaType>,
    /// MBID of the area type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// ISO 3166-1 codes (countries).
    #[serde(
        rename = "iso-3166-1-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_1_codes: Option<Vec<String>>,
    /// ISO 3166-2 codes (subdivisions).
    #[serde(
        rename = "iso-3166-2-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_2_codes: Option<Vec<String>>,
    /// ISO 3166-3 codes (former countries).
    #[serde(
        rename = "iso-3166-3-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_3_codes: Option<Vec<String>>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
}
mbid_kind!(Area, "area");

/// A genre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Genre {
    /// MBID.
    pub id: Mbid<Genre>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
}
mbid_kind!(Genre, "genre");
