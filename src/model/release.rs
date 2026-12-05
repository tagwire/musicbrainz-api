//! Release, its media, tracks and discs.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::common::{Alias, GenreTag, Tag, UserGenre, UserTag};
use super::de::{empty_as_none, opt_millis, ser_opt_millis};
use super::{
    Area, ArtistCredit, Collection, CountryCode, DataQuality, Label, LanguageCode, MediumFormat,
    Packaging, PartialDate, Recording, Relation, ReleaseGroup, ReleaseStatus, ScriptCode,
};
use crate::ids::{AnyMbid, Mbid, mbid::mbid_kind};

/// A release: one specific issue of a release group (a CD, a vinyl, a
/// digital release…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Release {
    /// MBID.
    pub id: Mbid<Release>,
    /// Title.
    pub title: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Status (official, promotion, bootleg…).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<ReleaseStatus>,
    /// MBID of the status.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_id: Option<AnyMbid>,
    /// Packaging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packaging: Option<Packaging>,
    /// MBID of the packaging.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packaging_id: Option<AnyMbid>,
    /// Data quality.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<DataQuality>,
    /// Earliest release date.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub date: Option<PartialDate>,
    /// Country of the earliest release event.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub country: Option<CountryCode>,
    /// Barcode. **Exception to the empty-means-`None` rule:** `Some("")` means "this release has no
    /// barcode", `None` means "unknown".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub barcode: Option<String>,
    /// Amazon ASIN.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub asin: Option<String>,
    /// Language and script of the track list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text_representation: Option<TextRepresentation>,
    /// Dates and areas where it was released.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_events: Option<Vec<ReleaseEvent>>,
    /// Cover Art Archive summary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover_art_archive: Option<CoverArtArchive>,
    /// Artist credit (`inc=artist-credits`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    /// Identifier of the artist credit (search results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit_id: Option<AnyMbid>,
    /// Labels and catalog numbers (`inc=labels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label_info: Option<Vec<LabelInfo>>,
    /// Media (`inc=media` or `inc=recordings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<Vec<Medium>>,
    /// Number of media (search results, `count`).
    #[serde(rename = "count", default, skip_serializing_if = "Option::is_none")]
    pub medium_count: Option<u32>,
    /// Number of tracks (search results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_count: Option<u32>,
    /// Release group (`inc=release-groups`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_group: Option<Box<ReleaseGroup>>,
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
    /// Collections that hold this release (`inc=collections`, or
    /// `inc=user-collections` for the user's private ones too).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collections: Option<Vec<Collection>>,
}
mbid_kind!(Release, "release");

/// Language and script of a release's track list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct TextRepresentation {
    /// Language (ISO 639-3).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub language: Option<LanguageCode>,
    /// Script (ISO 15924).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub script: Option<ScriptCode>,
}

/// A date and an area where a release was issued.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ReleaseEvent {
    /// Date.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub date: Option<PartialDate>,
    /// Area (country, or `[Worldwide]`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
}

/// What the Cover Art Archive holds for a release.
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the API object; each flag is independent"
)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CoverArtArchive {
    /// Some artwork exists.
    #[serde(default)]
    pub artwork: bool,
    /// Number of images.
    #[serde(default)]
    pub count: u32,
    /// A front cover exists.
    #[serde(default)]
    pub front: bool,
    /// A back cover exists.
    #[serde(default)]
    pub back: bool,
    /// Images are hidden at the copyright holder's request.
    #[serde(default)]
    pub darkened: bool,
}

/// A label and catalog number of a release.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct LabelInfo {
    /// Catalog number.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub catalog_number: Option<String>,
    /// Label (`None` when only a catalog number is known).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<Label>,
}

/// A medium of a release: a disc, a side pair, a digital medium…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Medium {
    /// MBID of the medium.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<Mbid<Medium>>,
    /// Position in the release (1-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// Title of the medium (usually empty).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub title: Option<String>,
    /// Format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<MediumFormat>,
    /// MBID of the format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_id: Option<AnyMbid>,
    /// Number of tracks.
    #[serde(default)]
    pub track_count: u32,
    /// Offset of the first track listed (pagination of track lists).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub track_offset: Option<u32>,
    /// Number of disc IDs (search results).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_count: Option<u32>,
    /// Disc IDs (`inc=discids`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub discs: Option<Vec<Disc>>,
    /// Pregap (hidden track before track 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pregap: Option<Track>,
    /// Tracks (`inc=recordings`; `track` in search results).
    #[serde(default, alias = "track", skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<Track>>,
    /// Data tracks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_tracks: Option<Vec<Track>>,
}
mbid_kind!(Medium, "medium");

/// A track: the position of a recording on a medium.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Track {
    /// MBID of the track (not of the recording).
    pub id: Mbid<Track>,
    /// Number as printed (`"A1"`, `"5"`…).
    pub number: String,
    /// Position on the medium (1-based).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    /// Title as printed on this release.
    pub title: String,
    /// Length.
    #[serde(
        default,
        deserialize_with = "opt_millis",
        serialize_with = "ser_opt_millis",
        skip_serializing_if = "Option::is_none"
    )]
    pub length: Option<Duration>,
    /// Artist credit of the track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_credit: Option<Vec<ArtistCredit>>,
    /// The recording.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<Box<Recording>>,
}
mbid_kind!(Track, "track");

/// A disc ID attached to a medium.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Disc {
    /// Disc ID (28 characters).
    pub id: String,
    /// Total sectors.
    pub sectors: u32,
    /// Number of track offsets.
    pub offset_count: u32,
    /// Track offsets, in sectors.
    #[serde(default)]
    pub offsets: Vec<u32>,
    /// Releases holding this disc (disc ID lookup only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<Vec<Release>>,
}
