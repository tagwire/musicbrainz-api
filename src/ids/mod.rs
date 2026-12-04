//! Identifiers. Every identifier is validated when it is built, so an invalid
//! value can never be inserted into a request URL.

mod codes;
mod disc;
mod editor;
pub(crate) mod mbid;

/// The collection model, also the kind of `Mbid<Collection>`.
pub use crate::model::Collection;
pub use codes::{Gtin, Isrc, Iswc};
pub use disc::{DiscId, Toc};
pub use editor::EditorName;
pub use mbid::{AnyMbid, Mbid, MbidKind};

/// An identifier could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {what}: {reason}")]
pub struct InvalidId {
    what: &'static str,
    reason: String,
}

impl InvalidId {
    pub(crate) const fn new(what: &'static str, reason: String) -> Self {
        Self { what, reason }
    }

    /// The kind of identifier that was expected (e.g. `"mbid"`).
    #[must_use]
    pub const fn what(&self) -> &'static str {
        self.what
    }

    /// Why the input was rejected.
    #[must_use]
    pub fn reason(&self) -> &str {
        &self.reason
    }
}
