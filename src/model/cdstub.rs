//! CD stubs: discs submitted without being added to the database.

use serde::{Deserialize, Serialize};

use super::de::empty_as_none;

/// A CD stub: a disc ID with a title, an artist and track titles,
/// submitted by a tagger but never added as a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct CdStub {
    /// Disc ID.
    pub id: String,
    /// Title.
    pub title: String,
    /// Artist name, as typed.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub artist: Option<String>,
    /// Barcode, as typed (sometimes `[none]`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub barcode: Option<String>,
    /// Comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Number of tracks (`count` in search results).
    #[serde(default, alias = "count", skip_serializing_if = "Option::is_none")]
    pub track_count: Option<u32>,
    /// Tracks (lookup only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tracks: Option<Vec<CdStubTrack>>,
}

/// A track of a CD stub.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct CdStubTrack {
    /// Title.
    pub title: String,
    /// Artist name, for various-artists discs.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub artist: Option<String>,
    /// Length, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<u64>,
}
