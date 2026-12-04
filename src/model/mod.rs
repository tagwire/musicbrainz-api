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
//! Phase 1 covers artists, releases (media, tracks, label info), release
//! groups, recordings, labels and relationships; the entities reached only
//! through relationships (work, URL, place…) are partial until phase 2.

mod artist;
mod cdstub;
mod codes;
mod collection;
mod common;
mod credit;
mod date;
mod de;
mod linked;
mod relation;
mod release;
mod release_group;
mod searched;
mod timestamp;
mod vocabulary;

pub use artist::{Area, Artist, Genre};
pub use cdstub::{CdStub, CdStubTrack};
pub use codes::{CountryCode, LanguageCode, ScriptCode};
pub use collection::Collection;
pub use common::{Alias, GenreTag, LifeSpan, Rating, Tag, UserGenre, UserRating, UserTag};
pub use credit::{ArtistCredit, credit_string};
pub use date::PartialDate;
pub use linked::{Coordinates, Event, Instrument, Place, Series, Url, Work, WorkAttribute};
pub use relation::{Relation, RelationTarget};
pub use release::{
    CoverArtArchive, Disc, LabelInfo, Medium, Release, ReleaseEvent, TextRepresentation, Track,
};
pub use release_group::{Label, Recording, ReleaseGroup};
pub use searched::{Annotation, TagName};
pub(crate) use timestamp::lenient_timestamp;
pub use timestamp::{InvalidTimestamp, Timestamp};
pub use vocabulary::{
    AliasType, AreaType, ArtistType, CollectionEntityType, CollectionType, DataQuality, Direction,
    EventType, Gender, InstrumentType, LabelType, MediumFormat, Packaging, PlaceType,
    ReleaseGroupPrimaryType, ReleaseGroupSecondaryType, ReleaseGroupType, ReleaseStatus,
    SeriesType, WorkType,
};
