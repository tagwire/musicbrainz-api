//! Search: `GET /ws/2/<entity>?query=<lucene>&limit&offset&dismax`.
//!
//! Typed Lucene queries per entity, generated from one table of fields
//! taken from the search server's schemas (`metabrainz/mbsssss`, the source
//! of the documentation's tables). Every value is escaped and quoted, so a
//! value can never change the structure of the query.
//!
//! ```
//! use musicbrainz_api::model::ReleaseGroupType;
//! use musicbrainz_api::query::{ReleaseGroupQuery, ReleaseQuery};
//!
//! // Clauses are joined with AND unless `or()` is called.
//! let q = ReleaseQuery::new().release("nevermind").artist("nirvana");
//! assert_eq!(q.to_lucene(), r#"release:"nevermind" AND artist:"nirvana""#);
//!
//! // User input is escaped: quotes cannot close the phrase.
//! let q = ReleaseQuery::new().release(r#"say "hi""#);
//! assert_eq!(q.to_lucene(), r#"release:"say \"hi\"""#);
//!
//! // OR, NOT and groups.
//! let q = ReleaseGroupQuery::new()
//!     .artist("nirvana")
//!     .group(
//!         ReleaseGroupQuery::new()
//!             .kind(ReleaseGroupType::Album)
//!             .or()
//!             .kind(ReleaseGroupType::Ep),
//!     )
//!     .not()
//!     .release_group("live");
//! assert_eq!(
//!     q.to_lucene(),
//!     r#"artist:"nirvana" AND (type:"Album" OR type:"EP") AND NOT releasegroup:"live""#,
//! );
//! ```

use std::fmt;
use std::marker::PhantomData;

use serde::de::DeserializeOwned;

use super::Limit;
use super::browse::Page;
use super::include::Entity;
use crate::endpoint::{Endpoint, PathWriter, QueryWriter, check_status, decode};
use crate::error::Error;
use crate::ids::Mbid;
use crate::model::{
    Annotation, Area, AreaType, Artist, ArtistType, CdStub, CountryCode, DataQuality, Event,
    EventType, Gender, Instrument, InstrumentType, Label, LabelType, LanguageCode, MediumFormat,
    Packaging, PartialDate, Place, PlaceType, Recording, Release, ReleaseGroup,
    ReleaseGroupPrimaryType, ReleaseGroupSecondaryType, ReleaseGroupType, ReleaseStatus,
    ScriptCode, Series, SeriesType, TagName, Timestamp, Track, Url, Work, WorkType,
    lenient_timestamp,
};
use crate::transport::RawResponse;

mod sealed {
    pub trait Sealed {}
}

/// What can be searched: entities, and the search-only results (CD stubs,
/// annotations, tags). Sealed.
pub trait Searchable: sealed::Sealed + serde::de::DeserializeOwned + 'static {
    /// Path segment, e.g. `"release-group"`.
    const SEARCH_PATH: &'static str;
    /// Key of the result list, e.g. `"release-groups"`.
    const SEARCH_LIST_KEY: &'static str;
    /// Typed query builder.
    type Query: Into<SearchQuery<Self>>;
}

/// A search result with its relevance score (0 to 100).
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Scored<T> {
    /// Relevance, 0 to 100.
    pub score: u8,
    /// The result.
    pub item: T,
}

/// A page of search results: [`Page`] of [`Scored`] items, with
/// [`Page::created`] set.
pub type SearchPage<T> = Page<Scored<T>>;

/// A Lucene query for entities of type `E`.
#[derive(PartialEq, Eq)]
pub struct SearchQuery<E> {
    text: String,
    entity: PhantomData<fn() -> E>,
}

impl<E> SearchQuery<E> {
    /// A raw Lucene query, sent as is: escaping is the caller's
    /// responsibility.
    ///
    /// ```
    /// use musicbrainz_api::model::Artist;
    /// use musicbrainz_api::query::SearchQuery;
    ///
    /// let q = SearchQuery::<Artist>::raw("artist:nirv* AND country:US");
    /// assert_eq!(q.as_str(), "artist:nirv* AND country:US");
    /// ```
    #[must_use]
    pub fn raw(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            entity: PhantomData,
        }
    }

    /// The query text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.text
    }
}

impl<E> Clone for SearchQuery<E> {
    fn clone(&self) -> Self {
        Self::raw(self.text.clone())
    }
}

impl<E> fmt::Debug for SearchQuery<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SearchQuery").field(&self.text).finish()
    }
}

/// Quotes a value as a Lucene phrase: only `\` and `"` are special inside
/// quotes, so the value is always read as one literal phrase.
pub(crate) fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len().saturating_add(2));
    out.push('"');
    for c in value.chars() {
        if c == '\\' || c == '"' {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Part {
    Clause(String),
    And,
    Or,
    Not,
}

/// Lucene expression under construction. Consecutive clauses are joined
/// with `AND`; dangling operators are dropped when rendering.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Lucene {
    parts: Vec<Part>,
}

impl Lucene {
    fn last_is_clause(&self) -> bool {
        matches!(self.parts.last(), Some(Part::Clause(_)))
    }

    pub(crate) fn clause(&mut self, text: String) {
        if self.last_is_clause() {
            self.parts.push(Part::And);
        }
        self.parts.push(Part::Clause(text));
    }

    pub(crate) fn field(&mut self, field: &str, value: &str) {
        self.clause(format!("{field}:{value}"));
    }

    pub(crate) fn binary(&mut self, op: Part) {
        if self.last_is_clause() {
            self.parts.push(op);
        } else if let Some(last @ (Part::And | Part::Or)) = self.parts.last_mut() {
            *last = op;
        }
    }

    pub(crate) fn not(&mut self) {
        if self.last_is_clause() {
            self.parts.push(Part::And);
        }
        if !matches!(self.parts.last(), Some(Part::Not)) {
            self.parts.push(Part::Not);
        }
    }

    pub(crate) fn group(&mut self, inner: &Self) {
        let text = inner.render();
        if !text.is_empty() {
            self.clause(format!("({text})"));
        }
    }

    pub(crate) fn render(&self) -> String {
        // Drop leading binary operators and any trailing operator.
        let mut parts: &[Part] = &self.parts;
        while let Some((Part::And | Part::Or, rest)) = parts.split_first() {
            parts = rest;
        }
        while let Some((Part::And | Part::Or | Part::Not, rest)) = parts.split_last() {
            parts = rest;
        }
        let words: Vec<&str> = parts
            .iter()
            .map(|p| match p {
                Part::Clause(c) => c.as_str(),
                Part::And => "AND",
                Part::Or => "OR",
                Part::Not => "NOT",
            })
            .collect();
        words.join(" ")
    }
}

/// Renders a value of a search field.
pub(crate) trait FieldValue {
    fn render(&self) -> String;
}

impl FieldValue for &str {
    fn render(&self) -> String {
        quote(self)
    }
}
impl FieldValue for crate::ids::AnyMbid {
    fn render(&self) -> String {
        quote(&self.to_string())
    }
}
impl<K> FieldValue for Mbid<K> {
    fn render(&self) -> String {
        quote(&self.to_string())
    }
}
impl FieldValue for u32 {
    fn render(&self) -> String {
        self.to_string()
    }
}
impl FieldValue for u64 {
    fn render(&self) -> String {
        self.to_string()
    }
}
impl FieldValue for bool {
    fn render(&self) -> String {
        self.to_string()
    }
}
impl FieldValue for PartialDate {
    fn render(&self) -> String {
        quote(&self.to_string())
    }
}
macro_rules! field_value_as_str {
    ($($ty:ty),*) => {$(
        impl FieldValue for $ty {
            fn render(&self) -> String {
                quote(self.as_str())
            }
        }
    )*};
}
field_value_as_str!(
    crate::ids::DiscId,
    CountryCode,
    LanguageCode,
    ScriptCode,
    ArtistType,
    Gender,
    LabelType,
    ReleaseGroupType,
    ReleaseGroupPrimaryType,
    ReleaseGroupSecondaryType,
    ReleaseStatus,
    MediumFormat,
    Packaging,
    DataQuality,
    AreaType,
    EventType,
    InstrumentType,
    PlaceType,
    SeriesType,
    WorkType
);

/// Declares a typed query builder from a table of `method "field": Type`.
macro_rules! search_query {
    (
        $(#[$meta:meta])*
        $name:ident for $entity:ty, list $list:literal {
            $( $(#[$fmeta:meta])* $method:ident $field:literal : $ty:ty ),+ $(,)?
        }
    ) => {
        search_query! {
            @impl $(#[$meta])* $name for $entity, list $list,
            path [<$entity as Entity>::PATH] {
                $( $(#[$fmeta])* $method $field : $ty ),+
            }
        }
    };
    (
        $(#[$meta:meta])*
        $name:ident for $entity:ty, list $list:literal, path $path:literal {
            $( $(#[$fmeta:meta])* $method:ident $field:literal : $ty:ty ),+ $(,)?
        }
    ) => {
        search_query! {
            @impl $(#[$meta])* $name for $entity, list $list, path [$path] {
                $( $(#[$fmeta])* $method $field : $ty ),+
            }
        }
    };
    (
        @impl $(#[$meta:meta])*
        $name:ident for $entity:ty, list $list:literal, path [$path:expr] {
            $( $(#[$fmeta:meta])* $method:ident $field:literal : $ty:ty ),+
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Default, PartialEq, Eq)]
        #[must_use]
        pub struct $name(Lucene);

        impl $name {
            /// An empty query.
            pub fn new() -> Self {
                Self::default()
            }

            $(
                $(#[$fmeta])*
                #[doc = concat!("Lucene field `", $field, "`.")]
                pub fn $method(mut self, value: $ty) -> Self {
                    self.0.field($field, &FieldValue::render(&value));
                    self
                }
            )+

            /// A phrase searched in the default fields.
            pub fn free_text(mut self, value: &str) -> Self {
                self.0.clause(quote(value));
                self
            }

            /// Joins the previous and next clauses with `AND` (the default).
            pub fn and(mut self) -> Self {
                self.0.binary(Part::And);
                self
            }

            /// Joins the previous and next clauses with `OR`.
            pub fn or(mut self) -> Self {
                self.0.binary(Part::Or);
                self
            }

            /// Negates the next clause.
            #[expect(
                clippy::should_implement_trait,
                reason = "negates the next clause, unlike `std::ops::Not`"
            )]
            pub fn not(mut self) -> Self {
                self.0.not();
                self
            }

            /// A parenthesised sub-query.
            pub fn group(mut self, inner: Self) -> Self {
                self.0.group(&inner.0);
                self
            }

            /// The rendered Lucene query.
            #[must_use]
            pub fn to_lucene(&self) -> String {
                self.0.render()
            }
        }

        impl From<$name> for SearchQuery<$entity> {
            fn from(q: $name) -> Self {
                SearchQuery::raw(q.0.render())
            }
        }

        impl sealed::Sealed for $entity {}

        impl Searchable for $entity {
            const SEARCH_PATH: &'static str = $path;
            const SEARCH_LIST_KEY: &'static str = $list;
            type Query = $name;
        }
    };
}

search_query! {
    /// Artist search query.
    ArtistQuery for Artist, list "artists" {
        alias "alias": &str,
        primary_alias "primary_alias": &str,
        area "area": &str,
        artist_id "arid": Mbid<Artist>,
        /// Name.
        artist "artist": &str,
        /// Name, accents significant.
        artist_accent "artistaccent": &str,
        begin "begin": PartialDate,
        begin_area "beginarea": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        country "country": CountryCode,
        end "end": PartialDate,
        end_area "endarea": &str,
        ended "ended": bool,
        gender "gender": Gender,
        ipi "ipi": &str,
        isni "isni": &str,
        sort_name "sortname": &str,
        tag "tag": &str,
        kind "type": ArtistType,
    }
}

search_query! {
    /// Label search query.
    LabelQuery for Label, list "labels" {
        alias "alias": &str,
        area "area": &str,
        begin "begin": PartialDate,
        /// Label code, without the `LC` prefix.
        label_code "code": u32,
        /// Disambiguation comment.
        comment "comment": &str,
        country "country": CountryCode,
        end "end": PartialDate,
        ended "ended": bool,
        ipi "ipi": &str,
        isni "isni": &str,
        /// Name.
        label "label": &str,
        /// Name, accents significant.
        label_accent "labelaccent": &str,
        label_id "laid": Mbid<Label>,
        release_count "release_count": u32,
        sort_name "sortname": &str,
        kind "type": LabelType,
        tag "tag": &str,
    }
}

search_query! {
    /// Recording search query.
    RecordingQuery for Recording, list "recordings" {
        alias "alias": &str,
        artist_id "arid": Mbid<Artist>,
        /// Combined credited artist name, join phrases included.
        artist "artist": &str,
        /// Name of any credited artist.
        artist_name "artistname": &str,
        /// Credited name of any artist.
        credit_name "creditname": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        country "country": CountryCode,
        /// Release date.
        date "date": PartialDate,
        /// Length, in milliseconds.
        duration_ms "dur": u64,
        first_release_date "firstreleasedate": PartialDate,
        format "format": MediumFormat,
        isrc "isrc": &str,
        /// Free-text track number (`"A1"`…).
        number "number": &str,
        /// Position of the medium in the release.
        position "position": u32,
        primary_type "primarytype": ReleaseGroupPrimaryType,
        /// Length, quantised in steps of 2 s.
        quantized_duration "qdur": u64,
        /// Title.
        recording "recording": &str,
        /// Title, accents significant.
        recording_accent "recordingaccent": &str,
        release_id "reid": Mbid<Release>,
        /// Release title.
        release "release": &str,
        release_group_id "rgid": Mbid<ReleaseGroup>,
        recording_id "rid": Mbid<Recording>,
        secondary_type "secondarytype": ReleaseGroupSecondaryType,
        status "status": ReleaseStatus,
        tag "tag": &str,
        track_id "tid": Mbid<Track>,
        /// Position of the track on its medium.
        track_number "tnum": u32,
        /// Number of tracks on the medium.
        tracks "tracks": u32,
        /// Number of tracks on the release.
        tracks_release "tracksrelease": u32,
        /// Release-group type (primary or secondary).
        kind "type": ReleaseGroupType,
        video "video": bool,
    }
}

search_query! {
    /// Release search query.
    ReleaseQuery for Release, list "releases" {
        alias "alias": &str,
        artist_id "arid": Mbid<Artist>,
        /// Combined credited artist name, join phrases included.
        artist "artist": &str,
        /// Name of any credited artist.
        artist_name "artistname": &str,
        asin "asin": &str,
        barcode "barcode": &str,
        catalog_number "catno": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        country "country": CountryCode,
        /// Credited name of any artist.
        credit_name "creditname": &str,
        date "date": PartialDate,
        /// Number of disc IDs.
        disc_ids "discids": u32,
        /// Number of disc IDs on one medium.
        disc_ids_medium "discidsmedium": u32,
        format "format": MediumFormat,
        label_id "laid": Mbid<Label>,
        /// Label name.
        label "label": &str,
        language "lang": LanguageCode,
        /// Number of media.
        mediums "mediums": u32,
        packaging "packaging": Packaging,
        primary_type "primarytype": ReleaseGroupPrimaryType,
        quality "quality": DataQuality,
        release_id "reid": Mbid<Release>,
        /// Title.
        release "release": &str,
        /// Title, accents significant.
        release_accent "releaseaccent": &str,
        release_group_id "rgid": Mbid<ReleaseGroup>,
        script "script": ScriptCode,
        secondary_type "secondarytype": ReleaseGroupSecondaryType,
        status "status": ReleaseStatus,
        tag "tag": &str,
        /// Number of tracks.
        tracks "tracks": u32,
        /// Number of tracks on one medium.
        tracks_medium "tracksmedium": u32,
        /// Release-group type (primary or secondary).
        kind "type": ReleaseGroupType,
    }
}

search_query! {
    /// Release group search query.
    ReleaseGroupQuery for ReleaseGroup, list "release-groups" {
        alias "alias": &str,
        artist_id "arid": Mbid<Artist>,
        /// Combined credited artist name, join phrases included.
        artist "artist": &str,
        /// Name of any credited artist.
        artist_name "artistname": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        /// Credited name of any artist.
        credit_name "creditname": &str,
        first_release_date "firstreleasedate": PartialDate,
        primary_type "primarytype": ReleaseGroupPrimaryType,
        release_id "reid": Mbid<Release>,
        /// Title of a release in the group.
        release "release": &str,
        /// Title.
        release_group "releasegroup": &str,
        /// Title, accents significant.
        release_group_accent "releasegroupaccent": &str,
        /// Number of releases.
        releases "releases": u32,
        release_group_id "rgid": Mbid<ReleaseGroup>,
        secondary_type "secondarytype": ReleaseGroupSecondaryType,
        /// Status of a release in the group.
        status "status": ReleaseStatus,
        tag "tag": &str,
        /// Primary or secondary type.
        kind "type": ReleaseGroupType,
    }
}

search_query! {
    /// Area search query.
    AreaQuery for Area, list "areas" {
        area_id "aid": Mbid<Area>,
        alias "alias": &str,
        /// Name.
        area "area": &str,
        /// Name, accents significant.
        area_accent "areaaccent": &str,
        begin "begin": PartialDate,
        /// Disambiguation comment.
        comment "comment": &str,
        end "end": PartialDate,
        ended "ended": bool,
        /// ISO 3166-1, -2 or -3 code.
        iso "iso": &str,
        sort_name "sortname": &str,
        tag "tag": &str,
        kind "type": AreaType,
    }
}

search_query! {
    /// Event search query.
    EventQuery for Event, list "events" {
        alias "alias": &str,
        /// Name of an area linked to the event.
        area "area": &str,
        artist_id "arid": Mbid<Artist>,
        /// Name of an artist linked to the event.
        artist "artist": &str,
        begin "begin": PartialDate,
        /// Disambiguation comment.
        comment "comment": &str,
        end "end": PartialDate,
        ended "ended": bool,
        event_id "eid": Mbid<Event>,
        /// Name.
        event "event": &str,
        /// Name, accents significant.
        event_accent "eventaccent": &str,
        place_id "pid": Mbid<Place>,
        /// Name of a place linked to the event.
        place "place": &str,
        tag "tag": &str,
        kind "type": EventType,
    }
}

search_query! {
    /// Instrument search query.
    InstrumentQuery for Instrument, list "instruments" {
        alias "alias": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        description "description": &str,
        instrument_id "iid": Mbid<Instrument>,
        /// Name.
        instrument "instrument": &str,
        /// Name, accents significant.
        instrument_accent "instrumentaccent": &str,
        tag "tag": &str,
        kind "type": InstrumentType,
    }
}

search_query! {
    /// Place search query. Coordinates (`lat`, `long`) need a raw query.
    PlaceQuery for Place, list "places" {
        address "address": &str,
        alias "alias": &str,
        /// Name of the place's area.
        area "area": &str,
        begin "begin": PartialDate,
        /// Disambiguation comment.
        comment "comment": &str,
        end "end": PartialDate,
        ended "ended": bool,
        place_id "pid": Mbid<Place>,
        /// Name.
        place "place": &str,
        /// Name, accents significant.
        place_accent "placeaccent": &str,
        kind "type": PlaceType,
    }
}

search_query! {
    /// Series search query.
    SeriesQuery for Series, list "series" {
        alias "alias": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        series_id "sid": Mbid<Series>,
        /// Name.
        series "series": &str,
        /// Name, accents significant.
        series_accent "seriesaccent": &str,
        tag "tag": &str,
        kind "type": SeriesType,
    }
}

search_query! {
    /// Work search query.
    WorkQuery for Work, list "works" {
        alias "alias": &str,
        artist_id "arid": Mbid<Artist>,
        /// Name of an artist linked to the work.
        artist "artist": &str,
        /// Disambiguation comment.
        comment "comment": &str,
        iswc "iswc": &str,
        /// Lyrics language.
        language "lang": LanguageCode,
        /// Title of a recording of the work.
        recording "recording": &str,
        recording_id "rid": Mbid<Recording>,
        tag "tag": &str,
        kind "type": WorkType,
        work_id "wid": Mbid<Work>,
        /// Title.
        work "work": &str,
        /// Title, accents significant.
        work_accent "workaccent": &str,
    }
}

search_query! {
    /// URL search query.
    UrlQuery for Url, list "urls" {
        /// Relationship type, e.g. `"wikidata"`.
        relation_type "relationtype": &str,
        /// MBID of an entity linked to the URL.
        target_id "targetid": &str,
        /// Type of an entity linked to the URL, e.g. `"artist"`.
        target_type "targettype": &str,
        url_id "uid": Mbid<Url>,
        /// The URL, exactly.
        url "url": &str,
    }
}

/// Search request. A pure, immutable value.
pub struct Search<E: Searchable> {
    query: SearchQuery<E>,
    limit: Option<Limit>,
    offset: u32,
    dismax: bool,
}

impl<E: Searchable> Search<E> {
    /// A search for `query`.
    #[must_use]
    pub fn new(query: impl Into<SearchQuery<E>>) -> Self {
        Self {
            query: query.into(),
            limit: None,
            offset: 0,
            dismax: false,
        }
    }

    /// Page size; without it the API default (25) applies.
    #[must_use]
    pub const fn limit(mut self, limit: Limit) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Offset of the first result.
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = offset;
        self
    }

    /// Dismax parser: the query is plain text, like the website's simple
    /// search (`dismax=true`).
    #[must_use]
    pub const fn dismax(mut self, dismax: bool) -> Self {
        self.dismax = dismax;
        self
    }

    /// Offset of the first result.
    #[must_use]
    pub const fn current_offset(&self) -> u32 {
        self.offset
    }

    /// Page size for iterators: `Limit::MAX` unless set.
    pub(crate) fn for_iteration(mut self) -> Self {
        if self.limit.is_none() {
            self.limit = Some(Limit::MAX);
        }
        self
    }
}

impl<E: Searchable> Clone for Search<E> {
    fn clone(&self) -> Self {
        Self {
            query: self.query.clone(),
            limit: self.limit,
            offset: self.offset,
            dismax: self.dismax,
        }
    }
}

impl<E: Searchable> fmt::Debug for Search<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Search")
            .field("entity", &E::SEARCH_PATH)
            .field("query", &self.query.text)
            .field("limit", &self.limit)
            .field("offset", &self.offset)
            .field("dismax", &self.dismax)
            .finish()
    }
}

/// A search page, decoded in one pass: `created`, `count`, `offset`, and
/// the result list, whose items carry their `score` next to the entity's
/// own fields. No intermediate `serde_json::Value`, so the peak memory
/// stays close to the decoded page, and `serde_path_to_error` still names
/// the failing item (`works[3].title`).
struct SearchEnvelope<E> {
    created: Option<Timestamp>,
    count: u32,
    offset: u32,
    items: Vec<Scored<E>>,
}

/// One result of a search page; private, so that `Scored` itself keeps no
/// `Deserialize` implementation in the public API.
struct ScoredItem<E>(Scored<E>);

impl<'de, E: Searchable> serde::Deserialize<'de> for SearchEnvelope<E> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::{IgnoredAny, MapAccess, Visitor};

        /// `created`, read leniently: an unreadable date is `None`.
        #[derive(serde::Deserialize)]
        struct Created(#[serde(deserialize_with = "lenient_timestamp")] Option<Timestamp>);

        struct EnvelopeVisitor<E>(PhantomData<fn() -> E>);
        impl<'de, E: Searchable> Visitor<'de> for EnvelopeVisitor<E> {
            type Value = SearchEnvelope<E>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a page of {} search results", E::SEARCH_LIST_KEY)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut page = SearchEnvelope {
                    created: None,
                    count: 0,
                    offset: 0,
                    items: Vec::new(),
                };
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    match key.as_ref() {
                        "created" => page.created = map.next_value::<Created>()?.0,
                        "count" => page.count = map.next_value::<Option<u32>>()?.unwrap_or(0),
                        "offset" => page.offset = map.next_value::<Option<u32>>()?.unwrap_or(0),
                        k if k == E::SEARCH_LIST_KEY => {
                            page.items = map
                                .next_value::<Option<Vec<ScoredItem<E>>>>()?
                                .unwrap_or_default()
                                .into_iter()
                                .map(|ScoredItem(s)| s)
                                .collect();
                        }
                        _ => {
                            map.next_value::<IgnoredAny>()?;
                        }
                    }
                }
                Ok(page)
            }
        }
        d.deserialize_map(EnvelopeVisitor(PhantomData))
    }
}

/// A result: the entity's fields plus `score`, a whole number or a string
/// (0 when missing or unreadable as a `u8`). The `score` entry is taken out of
/// the stream as the entity reads its fields; nothing is buffered.
impl<'de, E: DeserializeOwned> serde::Deserialize<'de> for ScoredItem<E> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        use serde::de::value::{MapAccessDeserializer, StringDeserializer};
        use serde::de::{DeserializeSeed, IntoDeserializer, MapAccess, Visitor};

        /// Forwards every entry but `score`, which it reads into `score`.
        struct WithoutScore<'s, A> {
            inner: A,
            score: &'s mut Option<u8>,
        }

        impl<'de, A: MapAccess<'de>> MapAccess<'de> for WithoutScore<'_, A> {
            type Error = A::Error;
            fn next_key_seed<K: DeserializeSeed<'de>>(
                &mut self,
                seed: K,
            ) -> Result<Option<K::Value>, A::Error> {
                while let Some(key) = self.inner.next_key::<String>()? {
                    if key == "score" {
                        let raw: serde_json::Value = self.inner.next_value()?;
                        let score = match raw {
                            serde_json::Value::Number(n) => n.as_u64(),
                            serde_json::Value::String(s) => s.trim().parse().ok(),
                            _ => None,
                        };
                        *self.score = score.and_then(|s| u8::try_from(s).ok());
                        continue;
                    }
                    let key: StringDeserializer<A::Error> = key.into_deserializer();
                    return seed.deserialize(key).map(Some);
                }
                Ok(None)
            }
            fn next_value_seed<V: DeserializeSeed<'de>>(
                &mut self,
                seed: V,
            ) -> Result<V::Value, A::Error> {
                self.inner.next_value_seed(seed)
            }
        }

        struct ScoredVisitor<E>(PhantomData<fn() -> E>);
        impl<'de, E: DeserializeOwned> Visitor<'de> for ScoredVisitor<E> {
            type Value = ScoredItem<E>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a search result")
            }
            fn visit_map<A: MapAccess<'de>>(self, map: A) -> Result<Self::Value, A::Error> {
                let mut score = None;
                let item = E::deserialize(MapAccessDeserializer::new(WithoutScore {
                    inner: map,
                    score: &mut score,
                }))?;
                Ok(ScoredItem(Scored {
                    score: score.unwrap_or(0),
                    item,
                }))
            }
        }
        d.deserialize_map(ScoredVisitor(PhantomData))
    }
}

impl<E: Searchable> Endpoint for Search<E> {
    type Output = SearchPage<E>;

    fn path(&self, out: &mut PathWriter) {
        out.segment(E::SEARCH_PATH);
    }

    fn query(&self, out: &mut QueryWriter) {
        out.pair("query", &self.query.text);
        if let Some(limit) = self.limit {
            out.pair("limit", &limit.to_string());
        }
        if self.offset > 0 {
            out.pair("offset", &self.offset.to_string());
        }
        if self.dismax {
            out.pair("dismax", "true");
        }
    }

    fn validate(&self) -> Result<(), Error> {
        if self.query.text.trim().is_empty() {
            return Err(Error::InvalidInput {
                what: crate::error::InputKind::SearchQuery,
                reason: "empty query".to_owned(),
            });
        }
        Ok(())
    }

    fn parse(&self, resp: RawResponse) -> Result<SearchPage<E>, Error> {
        check_status(&resp)?;
        let page: SearchEnvelope<E> = decode(&resp.body)?;
        Ok(Page::new_search(
            page.count,
            page.offset,
            page.created,
            page.items,
        ))
    }
}

/// Builder returned by `client.search(query)`; `send()` executes it.
#[derive(Debug)]
#[must_use = "a search does nothing until `send()` is called"]
pub struct SearchBuilder<'c, C, E: Searchable> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: Search<E>,
}

impl<C, E: Searchable> SearchBuilder<'_, C, E> {
    /// Page size.
    pub fn limit(mut self, limit: Limit) -> Self {
        self.endpoint = self.endpoint.limit(limit);
        self
    }

    /// Offset of the first result.
    pub fn offset(mut self, offset: u32) -> Self {
        self.endpoint = self.endpoint.offset(offset);
        self
    }

    /// Dismax parser (plain-text query).
    pub fn dismax(mut self, dismax: bool) -> Self {
        self.endpoint = self.endpoint.dismax(dismax);
        self
    }

    /// The pure endpoint value.
    #[must_use]
    pub fn endpoint(self) -> Search<E> {
        self.endpoint
    }
}

search_query! {
    /// CD stub search query.
    CdStubQuery for CdStub, list "cdstubs", path "cdstub" {
        /// When the stub was added.
        added "added": PartialDate,
        artist "artist": &str,
        barcode "barcode": &str,
        comment "comment": &str,
        disc_id "discid": crate::ids::DiscId,
        title "title": &str,
        /// Number of tracks.
        tracks "tracks": u32,
    }
}

search_query! {
    /// Annotation search query.
    AnnotationQuery for Annotation, list "annotations", path "annotation" {
        /// MBID of the annotated entity.
        entity "entity": crate::ids::AnyMbid,
        /// Name of the annotated entity.
        name "name": &str,
        /// Text of the annotation.
        text "text": &str,
        /// Kind of the annotated entity, e.g. `"artist"`.
        kind "type": &str,
    }
}

search_query! {
    /// Tag search query.
    TagQuery for TagName, list "tags", path "tag" {
        tag "tag": &str,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;
    use crate::endpoint::build_request;
    use crate::transport::Headers;

    #[test]
    fn typed_queries_render_quoted_and_joined() {
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        let q = RecordingQuery::new()
            .recording("Smells Like Teen Spirit")
            .artist_id(nirvana)
            .not()
            .kind(ReleaseGroupType::Live);
        assert_eq!(
            q.to_lucene(),
            r#"recording:"Smells Like Teen Spirit" AND arid:"5b11f4ce-a62d-471e-81fc-a69a8278c7da" AND NOT type:"Live""#
        );
        let q = ArtistQuery::new()
            .group(ArtistQuery::new().artist("a").or().artist("b"))
            .country("US".parse().unwrap())
            .or();
        assert_eq!(
            q.to_lucene(),
            r#"(artist:"a" OR artist:"b") AND country:"US""#
        );
        assert_eq!(ArtistQuery::new().and().or().to_lucene(), "");
    }

    #[test]
    fn special_characters_cannot_escape_the_phrase() {
        let q = ReleaseQuery::new().release(r#"AC/DC: "Back" \ (in) [black] && || !"#);
        assert_eq!(
            q.to_lucene(),
            r#"release:"AC/DC: \"Back\" \\ (in) [black] && || !""#
        );
    }

    /// Reads a quoted Lucene phrase back, as the query parser does.
    fn unquote(s: &str) -> Option<String> {
        let inner = s.strip_prefix('"')?.strip_suffix('"')?;
        let mut out = String::new();
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            match c {
                '\\' => out.push(chars.next()?),
                '"' => return None, // an unescaped quote would end the phrase
                c => out.push(c),
            }
        }
        Some(out)
    }

    proptest::proptest! {
        /// Any string is read back as one literal phrase.
        #[test]
        fn quoting_is_a_single_literal_phrase(s in ".*") {
            proptest::prop_assert_eq!(unquote(&quote(&s)), Some(s));
        }
    }

    #[test]
    fn parses_pages_with_scores_and_created() {
        let ep = Search::<Artist>::new(ArtistQuery::new().artist("nirvana"));
        let body = br#"{"created": "2026-12-01T20:12:15.867Z", "count": 40, "offset": 0,
            "artists": [
              {"id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da", "name": "Nirvana", "sort-name": "Nirvana", "score": 100},
              {"id": "00000000-0000-4000-8000-000000000001", "name": "N", "sort-name": "N", "score": "75"}
            ]}"#;
        let page = ep
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!((page.count, page.items.len()), (40, 2));
        assert_eq!(page.items[0].score, 100);
        assert_eq!(page.items[1].score, 75);
        assert_eq!(page.items[0].item.name, "Nirvana");
        assert_eq!(
            page.created.unwrap().to_string(),
            "2026-12-01T20:12:15.867Z"
        );
        assert!(
            Search::<Artist>::new(SearchQuery::raw("  "))
                .validate()
                .is_err()
        );
    }
    /// The page is decoded in one pass: an unreadable score becomes 0, a missing
    /// or `null` list is empty, and a bad item is named by its path.
    #[test]
    fn search_pages_are_decoded_leniently_and_errors_name_the_item() {
        let ep = Search::<Artist>::new(ArtistQuery::new().artist("nirvana"));
        let parse = |body: &str| ep.parse(RawResponse::new(200, Headers::new(), body.into()));
        let page = parse(
            r#"{"count": 3, "offset": 0, "created": "not a date", "artists": [
              {"score": true, "id": "00000000-0000-4000-8000-000000000001", "name": "A", "sort-name": "A"},
              {"id": "00000000-0000-4000-8000-000000000002", "name": "B", "sort-name": "B", "score": 101},
              {"id": "00000000-0000-4000-8000-000000000003", "score": 99.5, "name": "C", "sort-name": "C"}
            ], "extra": {"ignored": [1, 2]}}"#,
        )
        .unwrap();
        let scores: Vec<_> = page.items.iter().map(|s| s.score).collect();
        assert_eq!(scores, [0, 101, 0]);
        let names: Vec<_> = page.items.iter().map(|s| s.item.name.as_str()).collect();
        assert_eq!(names, ["A", "B", "C"]);
        assert_eq!((page.count, page.created), (3, None));

        for body in [r#"{"count": 0}"#, r#"{"count": 0, "artists": null}"#] {
            assert!(parse(body).unwrap().items.is_empty(), "{body}");
        }

        let err = parse(
            r#"{"count": 2, "artists": [
              {"id": "00000000-0000-4000-8000-000000000001", "name": "A", "sort-name": "A", "score": 100},
              {"id": "00000000-0000-4000-8000-000000000002", "name": 7, "sort-name": "B", "score": 90}
            ]}"#,
        )
        .unwrap_err();
        match err {
            Error::Decode { path, .. } => assert_eq!(path, "artists[1].name"),
            other => unreachable!("{other:?}"),
        }
    }

    /// Search-only results: CD stubs, annotations, tags.
    #[test]
    fn search_only_results() {
        let id: crate::ids::DiscId = "K8GqlfopSW_Cdc4S8fVDoQj680E-".parse().unwrap();
        assert_eq!(
            CdStubQuery::new().disc_id(id).tracks(12).to_lucene(),
            r#"discid:"K8GqlfopSW_Cdc4S8fVDoQj680E-" AND tracks:12"#
        );
        assert_eq!(
            AnnotationQuery::new()
                .kind("artist")
                .text("grunge")
                .to_lucene(),
            r#"type:"artist" AND text:"grunge""#
        );
        assert_eq!(
            TagQuery::new().tag("shoegaze").to_lucene(),
            r#"tag:"shoegaze""#
        );
        let body = br#"{"created": "2026-12-02T08:00:00Z", "count": 1, "offset": 0,
            "tags": [{"name": "shoegaze", "score": 100}]}"#;
        let page = Search::<TagName>::new(TagQuery::new().tag("shoegaze"))
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!(page.items[0].item.name, "shoegaze");
        assert_eq!(
            build_request(
                &crate::config::Settings {
                    user_agent: Some(
                        crate::config::UserAgent::new(
                            "T",
                            "1",
                            crate::config::Contact::email("t@e.org")
                        )
                        .unwrap()
                    ),
                    ..crate::config::Settings::default()
                },
                &Search::<CdStub>::new(CdStubQuery::new().title("nevermind"))
            )
            .unwrap()
            .url,
            "https://musicbrainz.org/ws/2/cdstub?query=title:%22nevermind%22&fmt=json"
        );
    }

    /// The other searchable entities.
    #[test]
    fn other_entity_queries_and_pages() {
        use crate::model::{EventType, LanguageCode, PlaceType};
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        assert_eq!(
            WorkQuery::new()
                .work("teen spirit")
                .language("eng".parse::<LanguageCode>().unwrap())
                .to_lucene(),
            r#"work:"teen spirit" AND lang:"eng""#
        );
        assert_eq!(
            EventQuery::new()
                .artist_id(nirvana)
                .kind(EventType::Concert)
                .to_lucene(),
            r#"arid:"5b11f4ce-a62d-471e-81fc-a69a8278c7da" AND type:"Concert""#
        );
        assert_eq!(
            PlaceQuery::new()
                .place("sound city")
                .kind(PlaceType::Studio)
                .ended(false)
                .to_lucene(),
            r#"place:"sound city" AND type:"Studio" AND ended:false"#
        );
        assert_eq!(
            UrlQuery::new().url("https://www.nirvana.com/").to_lucene(),
            r#"url:"https://www.nirvana.com/""#
        );
        assert_eq!(AreaQuery::new().iso("US-WA").to_lucene(), r#"iso:"US-WA""#);
        assert_eq!(
            SeriesQuery::new().series("peel").to_lucene(),
            r#"series:"peel""#
        );
        assert_eq!(
            InstrumentQuery::new().instrument("guitar").to_lucene(),
            r#"instrument:"guitar""#
        );
        // The list key of series equals the entity name.
        let body = br#"{"created": "2026-12-02T07:00:00Z", "count": 1, "offset": 0,
            "series": [{"id": "08680475-5910-4454-bf74-c8a317366f9e", "name": "S",
                        "disambiguation": "", "score": 100}]}"#;
        let page = Search::<Series>::new(SeriesQuery::new().series("s"))
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!((page.count, page.items[0].item.name.as_str()), (1, "S"));
        let body = br#"{"count": 1, "offset": 0, "works": [{"id":
            "9840e142-269d-3fa3-9805-041a9235c18a", "title": "Smells Like Teen Spirit",
            "score": 98}]}"#;
        let page = Search::<Work>::new(WorkQuery::new().work("x"))
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!(page.items[0].score, 98);
    }
}
