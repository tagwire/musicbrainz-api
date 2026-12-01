//! Includes (`inc=`), typed per entity and per context (ADR-006).
//!
//! Every include of the API has a fixed position in [`NAMES`]; a set of
//! includes is a bitset rendered in that order, so the same request always
//! produces the same URL (stable cache keys and fixtures).

use crate::model::Artist;

/// Every include name, in rendering order.
const NAMES: [&str; 36] = [
    // sub-queries
    "recordings",
    "releases",
    "release-groups",
    "works",
    "labels",
    "collections",
    "user-collections",
    // sub-query arguments
    "artist-credits",
    "various-artists",
    "media",
    "discids",
    "isrcs",
    // misc
    "aliases",
    "annotation",
    "tags",
    "ratings",
    "genres",
    "user-tags",
    "user-ratings",
    "user-genres",
    // relationships
    "area-rels",
    "artist-rels",
    "event-rels",
    "genre-rels",
    "instrument-rels",
    "label-rels",
    "place-rels",
    "recording-rels",
    "release-rels",
    "release-group-rels",
    "series-rels",
    "url-rels",
    "work-rels",
    // level modifiers
    "recording-level-rels",
    "work-level-rels",
    "release-group-level-rels",
];

mod sealed {
    pub trait Sealed {}
}

/// An include valid for some entity and context. Sealed.
pub trait Include: Copy + sealed::Sealed {
    /// Name sent to the API, e.g. `"aliases"`.
    fn api_name(self) -> &'static str;

    /// Whether this include needs authentication (`user-*`).
    fn requires_auth(self) -> bool {
        self.api_name().starts_with("user-")
    }

    #[doc(hidden)]
    fn position(self) -> u8;
}

/// Ordered, deduplicated set of includes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct IncSet(u64);

impl IncSet {
    pub(crate) fn insert<I: Include>(&mut self, inc: I) {
        self.0 |= 1u64.checked_shl(u32::from(inc.position())).unwrap_or(0);
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Names, in the canonical order.
    pub(crate) fn names(self) -> impl Iterator<Item = &'static str> {
        NAMES
            .iter()
            .enumerate()
            .filter(move |(i, _)| {
                u32::try_from(*i)
                    .ok()
                    .and_then(|i| self.0.checked_shr(i))
                    .is_some_and(|b| b & 1 == 1)
            })
            .map(|(_, n)| *n)
    }

    pub(crate) fn requires_auth(self) -> bool {
        self.names().any(|n| n.starts_with("user-"))
    }
}

/// Declares an include enum for one entity and context.
macro_rules! include_enum {
    (
        $(#[$meta:meta])*
        $name:ident { $( $(#[$vmeta:meta])* $variant:ident = $api:literal ),+ $(,)? }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $( $(#[$vmeta])* #[doc = concat!("`inc=", $api, "`")] $variant, )+
        }

        impl sealed::Sealed for $name {}

        impl Include for $name {
            fn api_name(self) -> &'static str {
                match self { $( Self::$variant => $api, )+ }
            }

            fn position(self) -> u8 {
                let name = self.api_name();
                let pos = NAMES.iter().position(|n| *n == name).unwrap_or(NAMES.len());
                u8::try_from(pos).unwrap_or(u8::MAX)
            }
        }
    };
}

include_enum! {
    /// Includes of an artist lookup.
    ///
    /// Phase 0 covers the includes whose data the [`Artist`] model can hold;
    /// sub-queries (`releases`…) and relationships arrive with their models.
    ArtistInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        Ratings = "ratings",
        Genres = "genres",
    }
}

/// Entities that can be looked up by MBID.
///
/// Sealed (through [`MbidKind`](crate::ids::MbidKind)).
pub trait Entity: crate::ids::MbidKind + serde::de::DeserializeOwned {
    /// Path segment, e.g. `"release-group"`.
    const PATH: &'static str;
    /// Includes accepted by a lookup.
    type LookupInc: Include;
}

impl Entity for Artist {
    const PATH: &'static str = "artist";
    type LookupInc = ArtistInc;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_positions_resolve() {
        let mut dedup = NAMES.to_vec();
        dedup.sort_unstable();
        dedup.dedup();
        assert_eq!(dedup.len(), NAMES.len());
        for inc in [
            ArtistInc::Aliases,
            ArtistInc::Annotation,
            ArtistInc::Tags,
            ArtistInc::Ratings,
            ArtistInc::Genres,
        ] {
            assert!(usize::from(inc.position()) < NAMES.len());
        }
    }

    #[test]
    fn set_is_ordered_and_deduplicated() {
        let mut s = IncSet::default();
        s.insert(ArtistInc::Genres);
        s.insert(ArtistInc::Aliases);
        s.insert(ArtistInc::Genres);
        assert_eq!(s.names().collect::<Vec<_>>(), ["aliases", "genres"]);
        assert!(!s.requires_auth());
    }
}
