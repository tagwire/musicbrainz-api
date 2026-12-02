//! Release group, recording and label.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::common::{Alias, GenreTag, LifeSpan, Rating, Tag, UserGenre, UserRating, UserTag};
use super::de::{empty_as_none, opt_millis, ser_opt_millis};
use super::{
    Area, ArtistCredit, CountryCode, LabelType, PartialDate, Relation, Release,
    ReleaseGroupPrimaryType, ReleaseGroupSecondaryType,
};
use crate::ids::{AnyMbid, Mbid, mbid::mbid_kind};

/// A release group: the abstract "album", grouping its releases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct ReleaseGroup {
    /// MBID.
    pub id: Mbid<ReleaseGroup>,
    /// Title.
    pub title: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Primary type (album, single, EP…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_type: Option<ReleaseGroupPrimaryType>,
    /// MBID of the primary type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary_type_id: Option<AnyMbid>,
    /// MBID of the primary type, as sent in search results (`type-id`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Secondary types (compilation, live…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_types: Option<Vec<ReleaseGroupSecondaryType>>,
    /// MBIDs of the secondary types.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secondary_type_ids: Option<Vec<AnyMbid>>,
    /// Date of the earliest release.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub first_release_date: Option<PartialDate>,
    /// Artist credit (`inc=artist-credits`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    /// Identifier of the artist credit (search results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit_id: Option<AnyMbid>,
    /// Releases (`inc=releases`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<Vec<Release>>,
    /// Number of releases (search results, `count`).
    #[serde(rename = "count", default, skip_serializing_if = "Option::is_none")]
    pub release_count: Option<u32>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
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
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(ReleaseGroup, "release-group");

/// A recording: a distinct audio (or video) recording.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Recording {
    /// MBID.
    pub id: Mbid<Recording>,
    /// Title.
    pub title: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Length (M7).
    #[serde(
        default,
        deserialize_with = "opt_millis",
        serialize_with = "ser_opt_millis",
        skip_serializing_if = "Option::is_none"
    )]
    pub length: Option<Duration>,
    /// Whether this is a video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<bool>,
    /// Date of the earliest release containing it.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub first_release_date: Option<PartialDate>,
    /// ISRCs (`inc=isrcs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrcs: Option<Vec<String>>,
    /// Artist credit (`inc=artist-credits`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    /// Identifier of the artist credit (search results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit_id: Option<AnyMbid>,
    /// Releases containing it (`inc=releases`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<Vec<Release>>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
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
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Recording, "recording");

/// A label: imprint, production company, distributor…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Label {
    /// MBID.
    pub id: Mbid<Label>,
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
    /// Label type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<LabelType>,
    /// MBID of the label type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Label code (`LC-xxxx`), as a number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_code: Option<u32>,
    /// Country code.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub country: Option<CountryCode>,
    /// Area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// IPI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipis: Option<Vec<String>>,
    /// ISNI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isnis: Option<Vec<String>>,
    /// Releases (`inc=releases`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<Vec<Release>>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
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
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Label, "label");
