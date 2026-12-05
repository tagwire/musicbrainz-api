//! Includes (`inc=`), typed per entity and per context (ADR-006).
//!
//! Every include of the API has a fixed position in `NAMES`; a set of
//! includes is a bitset rendered in that order, so the same request always
//! produces the same URL (stable cache keys and fixtures).
//!
//! Including another entity's include does not compile; dependencies between
//! includes (e.g. `isrcs` needs `recordings`) are checked at run time, before
//! anything is sent, and fail with [`Error::InvalidInput`].
//!
//! The `user-*` includes return the authenticated user's own tags,
//! genres and rating: a request using one needs a token, checked before
//! anything is sent.

use crate::error::Error;
use crate::model::{
    Area, Artist, Collection, Event, Genre, Instrument, Label, Place, Recording, Release,
    ReleaseGroup, Series, Url, Work,
};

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
    fn position(self) -> u8 {
        let name = self.api_name();
        let pos = NAMES.iter().position(|n| *n == name).unwrap_or(NAMES.len());
        u8::try_from(pos).unwrap_or(u8::MAX)
    }
}

/// A dependency: `include` is only valid with at least one of `needs_any`.
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct Rule {
    include: &'static str,
    needs_any: &'static [&'static str],
}

pub(crate) const fn rule(include: &'static str, needs_any: &'static [&'static str]) -> Rule {
    Rule { include, needs_any }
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

    pub(crate) fn contains(self, name: &str) -> bool {
        self.names().any(|n| n == name)
    }

    pub(crate) fn requires_auth(self) -> bool {
        self.names().any(|n| n.starts_with("user-"))
    }

    /// Checks the dependencies of `rules`, plus the rule common to every
    /// entity: a level modifier needs a relationship include.
    pub(crate) fn check(self, rules: &[Rule]) -> Result<(), Error> {
        for r in rules {
            if self.contains(r.include) && !r.needs_any.iter().any(|n| self.contains(n)) {
                return Err(Error::InvalidInput {
                    what: crate::error::InputKind::Includes,
                    reason: format!("`{}` needs one of: {}", r.include, r.needs_any.join(", ")),
                });
            }
        }
        let has_level = self.names().any(|n| n.ends_with("-level-rels"));
        let has_rels = self
            .names()
            .any(|n| n.ends_with("-rels") && !n.ends_with("-level-rels"));
        if has_level && !has_rels {
            return Err(Error::InvalidInput {
                what: crate::error::InputKind::Includes,
                reason: "a level modifier (`*-level-rels`) needs a relationship include".to_owned(),
            });
        }
        Ok(())
    }
}

/// Declares an include enum; `+ rels` adds `Rel(Rel)`, `+ levels` adds
/// `Level(RelLevel)`, with the matching `From` conversions.
macro_rules! include_enum {
    ($(#[$meta:meta])* $name:ident { $($body:tt)* }) => {
        include_enum!(@impl $(#[$meta])* $name { $($body)* } []);
    };
    ($(#[$meta:meta])* $name:ident { $($body:tt)* } + rels) => {
        include_enum!(@impl $(#[$meta])* $name { $($body)* } [Rel(Rel)]);
    };
    ($(#[$meta:meta])* $name:ident { $($body:tt)* } + rels + levels) => {
        include_enum!(@impl $(#[$meta])* $name { $($body)* } [Rel(Rel), Level(RelLevel)]);
    };
    (
        @impl $(#[$meta:meta])* $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $api:literal ),* $(,)?
        } [ $( $ev:ident ( $et:ident ) ),* ]
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $( $(#[$vmeta])* #[doc = concat!("`inc=", $api, "`")] $variant, )*
            $( #[doc = concat!("See [`", stringify!($et), "`].")] $ev($et), )*
        }

        impl sealed::Sealed for $name {}

        #[cfg(test)]
        impl $name {
            /// Every value, the wrapped ones included.
            fn all() -> Vec<Self> {
                #[allow(unused_mut, reason = "not every enum wraps another")]
                let mut all = vec![$( Self::$variant ),*];
                $( all.extend($et::all().into_iter().map(Self::$ev)); )*
                all
            }
        }

        impl Include for $name {
            fn api_name(self) -> &'static str {
                match self {
                    $( Self::$variant => $api, )*
                    $( Self::$ev(inner) => inner.api_name(), )*
                }
            }
        }

        $(
            impl From<$et> for $name {
                fn from(inner: $et) -> Self {
                    Self::$ev(inner)
                }
            }
        )*
    };
}

include_enum! {
    /// Relationship includes: `X-rels` returns the relationships **to
    /// entities of type X**. Valid for every entity.
    Rel {
        Area = "area-rels",
        Artist = "artist-rels",
        Event = "event-rels",
        Genre = "genre-rels",
        Instrument = "instrument-rels",
        Label = "label-rels",
        Place = "place-rels",
        Recording = "recording-rels",
        Release = "release-rels",
        ReleaseGroup = "release-group-rels",
        Series = "series-rels",
        Url = "url-rels",
        Work = "work-rels",
    }
}

include_enum! {
    /// Level modifiers: they extend relationship includes to the recordings
    /// or works of a release (with `recordings`). Meaningless alone.
    RelLevel {
        Recording = "recording-level-rels",
        Work = "work-level-rels",
        ReleaseGroup = "release-group-level-rels",
    }
}

include_enum! {
    /// Includes of an artist lookup.
    ///
    /// Sub-queries return at most 25 linked entities: browse for all of them.
    ArtistInc {
        Recordings = "recordings",
        Releases = "releases",
        ReleaseGroups = "release-groups",
        Works = "works",
        /// Needs `Releases`.
        VariousArtists = "various-artists",
        Media = "media",
        DiscIds = "discids",
        Isrcs = "isrcs",
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a release lookup.
    ReleaseInc {
        ArtistCredits = "artist-credits",
        Labels = "labels",
        Recordings = "recordings",
        ReleaseGroups = "release-groups",
        Media = "media",
        DiscIds = "discids",
        /// Needs `Recordings`.
        Isrcs = "isrcs",
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
        /// The public collections that hold this release.
        Collections = "collections",
        /// The collections that hold this release, the authenticated user's
        /// private ones included (token required).
        UserCollections = "user-collections",
    } + rels + levels
}

include_enum! {
    /// Includes of a release group lookup.
    ReleaseGroupInc {
        Releases = "releases",
        ArtistCredits = "artist-credits",
        Media = "media",
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a recording lookup.
    RecordingInc {
        Releases = "releases",
        ReleaseGroups = "release-groups",
        ArtistCredits = "artist-credits",
        Media = "media",
        Isrcs = "isrcs",
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a label lookup.
    LabelInc {
        Releases = "releases",
        Media = "media",
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of an artist browse.
    ArtistBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a release browse (no ratings).
    ReleaseBrowseInc {
        ArtistCredits = "artist-credits",
        Labels = "labels",
        Recordings = "recordings",
        ReleaseGroups = "release-groups",
        Media = "media",
        DiscIds = "discids",
        /// Needs `Recordings`.
        Isrcs = "isrcs",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a release group browse.
    ReleaseGroupBrowseInc {
        ArtistCredits = "artist-credits",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a recording browse.
    RecordingBrowseInc {
        ArtistCredits = "artist-credits",
        Isrcs = "isrcs",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a label browse.
    LabelBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of an area lookup.
    AreaInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of an event lookup.
    EventInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a genre lookup.
    ///
    /// The server accepts them but, as of December 2026, returns neither
    /// aliases nor annotation for a genre.
    GenreInc {
        Aliases = "aliases",
        Annotation = "annotation",
    }
}

include_enum! {
    /// Includes of an instrument lookup.
    InstrumentInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a place lookup.
    PlaceInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a series lookup.
    SeriesInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a work lookup.
    WorkInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a URL lookup: relationships only.
    UrlInc {} + rels
}

include_enum! {
    /// Includes of an area browse.
    AreaBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of an event browse.
    EventBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a collection lookup: none.
    CollectionInc {}
}

include_enum! {
    /// Includes of a collection browse.
    CollectionBrowseInc {
        /// The editor's private collections too; requires authentication.
        UserCollections = "user-collections",
    }
}

include_enum! {
    /// Includes of a genre browse.
    GenreBrowseInc {
        Annotation = "annotation",
    }
}

include_enum! {
    /// Includes of an instrument browse.
    InstrumentBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a place browse (no ratings).
    PlaceBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a series browse (no ratings).
    SeriesBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

include_enum! {
    /// Includes of a work browse.
    WorkBrowseInc {
        Aliases = "aliases",
        Annotation = "annotation",
        Tags = "tags",
        /// The authenticated user's own tags (token required).
        UserTags = "user-tags",
        Ratings = "ratings",
        /// The authenticated user's own rating (token required).
        UserRatings = "user-ratings",
        Genres = "genres",
        /// The authenticated user's own genres (token required).
        UserGenres = "user-genres",
    } + rels
}

/// Entities that can be looked up by MBID.
///
/// Sealed (through [`MbidKind`](crate::ids::MbidKind)).
pub trait Entity: crate::ids::MbidKind + serde::de::DeserializeOwned {
    /// Path segment, e.g. `"release-group"`.
    const PATH: &'static str;
    /// Includes accepted by a lookup.
    type LookupInc: Include;
    #[doc(hidden)]
    const LOOKUP_RULES: &'static [Rule];
}

impl Entity for Artist {
    const PATH: &'static str = "artist";
    type LookupInc = ArtistInc;
    const LOOKUP_RULES: &'static [Rule] = &[
        rule("various-artists", &["releases"]),
        rule("media", &["releases"]),
        rule("discids", &["releases"]),
        rule("isrcs", &["recordings"]),
    ];
}

impl Entity for Release {
    const PATH: &'static str = "release";
    type LookupInc = ReleaseInc;
    const LOOKUP_RULES: &'static [Rule] = &[
        rule("isrcs", &["recordings"]),
        rule("recording-level-rels", &["recordings"]),
        rule("work-level-rels", &["recordings"]),
    ];
}

impl Entity for ReleaseGroup {
    const PATH: &'static str = "release-group";
    type LookupInc = ReleaseGroupInc;
    const LOOKUP_RULES: &'static [Rule] = &[rule("media", &["releases"])];
}

impl Entity for Recording {
    const PATH: &'static str = "recording";
    type LookupInc = RecordingInc;
    const LOOKUP_RULES: &'static [Rule] = &[rule("media", &["releases"])];
}

impl Entity for Label {
    const PATH: &'static str = "label";
    type LookupInc = LabelInc;
    const LOOKUP_RULES: &'static [Rule] = &[rule("media", &["releases"])];
}

impl Entity for Area {
    const PATH: &'static str = "area";
    type LookupInc = AreaInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Event {
    const PATH: &'static str = "event";
    type LookupInc = EventInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Collection {
    const PATH: &'static str = "collection";
    type LookupInc = CollectionInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Genre {
    const PATH: &'static str = "genre";
    type LookupInc = GenreInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Instrument {
    const PATH: &'static str = "instrument";
    type LookupInc = InstrumentInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Place {
    const PATH: &'static str = "place";
    type LookupInc = PlaceInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Series {
    const PATH: &'static str = "series";
    type LookupInc = SeriesInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Work {
    const PATH: &'static str = "work";
    type LookupInc = WorkInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
}

impl Entity for Url {
    const PATH: &'static str = "url";
    type LookupInc = UrlInc;
    const LOOKUP_RULES: &'static [Rule] = &[];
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
        let positions = [
            ArtistInc::Aliases.position(),
            ArtistInc::Rel(Rel::Url).position(),
            ReleaseInc::Level(RelLevel::Recording).position(),
            RecordingInc::Isrcs.position(),
            ReleaseBrowseInc::Isrcs.position(),
        ];
        for p in positions {
            assert!(usize::from(p) < NAMES.len());
        }
    }

    #[test]
    fn every_include_has_a_name_and_every_name_an_include() {
        let mut used = std::collections::BTreeSet::new();
        macro_rules! check {
            ($($e:ident),*) => {$(
                for inc in $e::all() {
                    let name = inc.api_name();
                    assert!(usize::from(inc.position()) < NAMES.len(), "{name} not in NAMES");
                    used.insert(name);
                }
            )*};
        }
        check!(
            Rel,
            RelLevel,
            ArtistInc,
            ReleaseInc,
            ReleaseGroupInc,
            RecordingInc,
            LabelInc,
            ArtistBrowseInc,
            ReleaseBrowseInc,
            ReleaseGroupBrowseInc,
            RecordingBrowseInc,
            LabelBrowseInc,
            AreaInc,
            EventInc,
            GenreInc,
            InstrumentInc,
            PlaceInc,
            SeriesInc,
            WorkInc,
            UrlInc,
            AreaBrowseInc,
            EventBrowseInc,
            CollectionInc,
            CollectionBrowseInc,
            GenreBrowseInc,
            InstrumentBrowseInc,
            PlaceBrowseInc,
            SeriesBrowseInc,
            WorkBrowseInc
        );
        let all: std::collections::BTreeSet<_> = NAMES.into_iter().collect();
        assert_eq!(used, all);
    }

    #[test]
    fn set_is_ordered_and_deduplicated() {
        let mut s = IncSet::default();
        s.insert(ArtistInc::Genres);
        s.insert(ArtistInc::from(Rel::Url));
        s.insert(ArtistInc::Aliases);
        s.insert(ArtistInc::Genres);
        assert_eq!(
            s.names().collect::<Vec<_>>(),
            ["aliases", "genres", "url-rels"]
        );
        assert!(!s.requires_auth());
    }

    fn set<I: Include>(incs: &[I]) -> IncSet {
        let mut s = IncSet::default();
        for i in incs {
            s.insert(*i);
        }
        s
    }

    #[test]
    fn dependencies_are_checked() {
        let ok = set(&[ArtistInc::Releases, ArtistInc::VariousArtists]);
        assert!(ok.check(Artist::LOOKUP_RULES).is_ok());
        let missing = set(&[ArtistInc::VariousArtists]);
        assert!(missing.check(Artist::LOOKUP_RULES).is_err());
        let isrcs = set(&[ReleaseInc::Isrcs]);
        assert!(isrcs.check(Release::LOOKUP_RULES).is_err());
        // A level modifier needs a relationship include, and recordings.
        let level = set(&[
            ReleaseInc::Recordings,
            ReleaseInc::Level(RelLevel::Recording),
        ]);
        assert!(level.check(Release::LOOKUP_RULES).is_err());
        let level_ok = set(&[
            ReleaseInc::Recordings,
            ReleaseInc::Level(RelLevel::Recording),
            ReleaseInc::Rel(Rel::Artist),
        ]);
        assert!(level_ok.check(Release::LOOKUP_RULES).is_ok());
        // Recording ISRCs need nothing else.
        assert!(
            set(&[RecordingInc::Isrcs])
                .check(Recording::LOOKUP_RULES)
                .is_ok()
        );
    }
}
