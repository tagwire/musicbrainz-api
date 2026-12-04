//! Types shared by several entities.

use serde::{Deserialize, Serialize};

use super::de::empty_as_none;
use super::{AliasType, PartialDate};
use crate::ids::{AnyMbid, Mbid};

/// Begin and end of an entity's existence.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct LifeSpan {
    /// Begin date.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub begin: Option<PartialDate>,
    /// End date.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub end: Option<PartialDate>,
    /// Whether it has ended (may be `true` without an end date).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<bool>,
}

/// Alternative name of an entity.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Alias {
    /// The alias.
    pub name: String,
    /// Sort name.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub sort_name: Option<String>,
    /// Alias type.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AliasType>,
    /// MBID of the alias type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Locale, e.g. `ja` or `en_US`.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub locale: Option<String>,
    /// Whether this is the primary alias for its locale.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub primary: Option<bool>,
    /// Begin date (`begin-date` in search results).
    #[serde(
        default,
        alias = "begin-date",
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub begin: Option<PartialDate>,
    /// End date (`end-date` in search results).
    #[serde(
        default,
        alias = "end-date",
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub end: Option<PartialDate>,
    /// Whether the alias is no longer used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<bool>,
}

/// A folksonomy tag with its vote count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Tag {
    /// Tag name.
    pub name: String,
    /// Net votes.
    #[serde(default)]
    pub count: i32,
}

/// A genre attached to an entity, with its vote count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct GenreTag {
    /// MBID of the genre.
    pub id: Mbid<super::Genre>,
    /// Genre name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Net votes.
    #[serde(default)]
    pub count: i32,
}

/// One of the authenticated user's own tags (`inc=user-tags`): only the
/// tags they voted for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UserTag {
    /// Tag name.
    pub name: String,
}

/// One of the authenticated user's own genres (`inc=user-genres`): only
/// the genres they voted for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UserGenre {
    /// MBID of the genre.
    pub id: Mbid<super::Genre>,
    /// Genre name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
}

/// The authenticated user's own rating (`inc=user-ratings`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct UserRating {
    /// 0 to 100, in steps of 20 (one star); `None` when not rated.
    #[serde(default)]
    pub value: Option<u8>,
}

/// Average rating of an entity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Rating {
    /// Average, 0 to 5 (`None` without votes).
    #[serde(default)]
    pub value: Option<f32>,
    /// Number of votes.
    #[serde(default)]
    pub votes_count: u32,
}
