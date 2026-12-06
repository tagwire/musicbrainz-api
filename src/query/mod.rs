//! Typed requests.

mod browse;
mod by_code;
mod by_disc;
mod by_url;
mod filter;
mod genres;
mod include;
mod limit;
mod lookup;
mod paginate;
pub(crate) mod search;

pub use browse::{Browsable, Browse, BrowseBuilder, BrowseBy, BrowseStart, Page};
pub use by_code::{ByCode, ByCodeBuilder, LookupCode};
pub use by_disc::{DiscIdResult, DiscLookup, DiscLookupBuilder};
pub use by_url::{ByUrlsBuilder, MAX_URLS_PER_REQUEST, UrlLookup, UrlsOutcome};
pub use genres::{AllGenres, GenreNames, GenreNamesBuilder, GenresBuilder};
pub use include::{
    AreaBrowseInc, AreaInc, ArtistBrowseInc, ArtistInc, CollectionBrowseInc, CollectionInc, Entity,
    EventBrowseInc, EventInc, GenreBrowseInc, GenreInc, Include, InstrumentBrowseInc,
    InstrumentInc, LabelBrowseInc, LabelInc, PlaceBrowseInc, PlaceInc, RecordingBrowseInc,
    RecordingInc, Rel, RelLevel, ReleaseBrowseInc, ReleaseGroupBrowseInc, ReleaseGroupInc,
    ReleaseInc, Rule, SeriesBrowseInc, SeriesInc, UrlInc, WorkBrowseInc, WorkInc,
};
pub use limit::{InvalidLimit, Limit};
pub use lookup::Lookup;
pub use paginate::PagedEndpoint;
pub(crate) use paginate::Paginator;
pub use search::{
    AnnotationQuery, AreaQuery, ArtistQuery, CdStubQuery, EventQuery, InstrumentQuery, LabelQuery,
    PlaceQuery, RecordingQuery, ReleaseGroupQuery, ReleaseQuery, Scored, Search, SearchBuilder,
    SearchPage, SearchQuery, Searchable, SeriesQuery, TagQuery, UrlQuery, WorkQuery,
};

/// Builder returned by `client.lookup(id)`; `send()` executes it.
#[derive(Debug)]
#[must_use = "a lookup does nothing until `send()` is called"]
pub struct LookupBuilder<'c, C, E: Entity> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: Lookup<E>,
}

impl<C, E: Entity> LookupBuilder<'_, C, E> {
    /// Adds an include.
    pub fn with(mut self, inc: impl Into<E::LookupInc>) -> Self {
        self.endpoint = self.endpoint.with(inc);
        self
    }

    /// Keeps only the linked release groups (or releases) of this type.
    /// See [`Lookup::release_group_type`].
    pub fn release_group_type(mut self, t: crate::model::ReleaseGroupType) -> Self {
        self.endpoint = self.endpoint.release_group_type(t);
        self
    }

    /// Keeps only the linked releases with this status.
    /// See [`Lookup::release_status`].
    pub fn release_status(mut self, s: crate::model::ReleaseStatus) -> Self {
        self.endpoint = self.endpoint.release_status(s);
        self
    }

    /// The pure endpoint value, for advanced use and tests.
    #[must_use]
    pub fn endpoint(self) -> Lookup<E> {
        self.endpoint
    }
}
