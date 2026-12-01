//! Data models.
//!
//! Rules applied to every entity (see the design notes, M1–M13):
//! - every public struct is `#[non_exhaustive]`;
//! - fields that depend on an include, or are not guaranteed, are `Option`;
//! - `""` and `null` become `None`;
//! - vocabularies are open (`Unknown(String)`), ISO codes are typed;
//! - dates are [`PartialDate`]; an unparsable date never fails a response;
//! - `Serialize` uses the API field names.
//!
//! Phase 0 provides a partial [`Artist`] only.

mod artist;
mod codes;
mod common;
mod date;
mod de;
mod vocabulary;

pub use artist::{Area, Artist, Genre};
pub use codes::{CountryCode, LanguageCode, ScriptCode};
pub use common::{Alias, GenreTag, LifeSpan, Rating, Tag};
pub use date::PartialDate;
pub use vocabulary::{AliasType, AreaType, ArtistType, Gender, ReleaseGroupType, ReleaseStatus};
