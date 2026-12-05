//! Browse: `GET /ws/2/<entity>?<linked>=<mbid>&limit&offset&inc` (ADR-013).
//!
//! `client.browse::<E>().by(id)`: the URL parameter follows from the type of
//! `id`, from one table (01-reference-api.md §5) that also generates the
//! "browsable by" lists of the documentation.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Limit;
use super::filter::Filters;
use super::include::{
    AreaBrowseInc, ArtistBrowseInc, CollectionBrowseInc, Entity, EventBrowseInc, GenreBrowseInc,
    IncSet, Include, InstrumentBrowseInc, LabelBrowseInc, PlaceBrowseInc, RecordingBrowseInc,
    ReleaseBrowseInc, ReleaseGroupBrowseInc, Rule, SeriesBrowseInc, WorkBrowseInc, rule,
};
use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter, parse_json};
use crate::error::Error;
use crate::ids::{EditorName, Mbid};
use crate::model::Collection;
use crate::model::{
    Area, Artist, Event, Genre, Instrument, Label, Place, Recording, Release, ReleaseGroup,
    ReleaseGroupType, ReleaseStatus, Series, Track, Work,
};
use crate::transport::RawResponse;

/// Entities that can be browsed. Sealed (through [`Entity`]).
pub trait Browsable: Entity {
    /// Key of the list in a page, e.g. `"artists"`.
    const LIST_KEY: &'static str;
    /// Includes accepted by a browse (they differ from lookup includes).
    type BrowseInc: Include;
    #[doc(hidden)]
    const BROWSE_RULES: &'static [Rule];
}

/// `Self` can be browsed by entities of type `L`.
///
/// The URL parameter is derived from the identifier's type, so the
/// parameter and the identifier cannot disagree.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be browsed by `{L}`",
    label = "not a valid browse for `{Self}`",
    note = "see the \"browsable by\" table in the documentation of `{Self}`"
)]
pub trait BrowseBy<L>: Browsable {
    /// URL parameter, e.g. `"area"`.
    const PARAM: &'static str;
}

/// The table of 01-reference-api.md §5 (browse by collection is listed
/// but has no fixture yet).
macro_rules! browsable {
    ($entity:ty, $list:literal, $inc:ty, [$($rules:expr),*], { $( $linked:ty => $param:literal ),+ $(,)? }) => {
        impl Browsable for $entity {
            const LIST_KEY: &'static str = $list;
            type BrowseInc = $inc;
            const BROWSE_RULES: &'static [Rule] = &[$($rules),*];
        }
        $(
            impl BrowseBy<$linked> for $entity {
                const PARAM: &'static str = $param;
            }
        )+
    };
}

browsable!(Artist, "artists", ArtistBrowseInc, [], {
    Area => "area",
    Collection => "collection",
    Recording => "recording",
    Release => "release",
    ReleaseGroup => "release-group",
    Work => "work",
});
browsable!(Label, "labels", LabelBrowseInc, [], {
    Area => "area",
    Collection => "collection",
    Release => "release",
});
browsable!(Recording, "recordings", RecordingBrowseInc, [], {
    Artist => "artist",
    Collection => "collection",
    Release => "release",
    Work => "work",
});
// `track_artist` (an artist appearing on a track only) uses `by_track_artist`.
browsable!(Release, "releases", ReleaseBrowseInc, [rule("isrcs", &["recordings"])], {
    Area => "area",
    Artist => "artist",
    Collection => "collection",
    Label => "label",
    Recording => "recording",
    ReleaseGroup => "release-group",
    Track => "track",
});
browsable!(ReleaseGroup, "release-groups", ReleaseGroupBrowseInc, [], {
    Artist => "artist",
    Collection => "collection",
    Release => "release",
});
// Phase 2.
browsable!(Area, "areas", AreaBrowseInc, [], {
    Collection => "collection",
});
browsable!(Event, "events", EventBrowseInc, [], {
    Area => "area",
    Artist => "artist",
    Collection => "collection",
    Event => "event",
    Place => "place",
});
browsable!(Collection, "collections", CollectionBrowseInc, [], {
    Area => "area",
    Artist => "artist",
    Event => "event",
    Label => "label",
    Place => "place",
    Recording => "recording",
    Release => "release",
    ReleaseGroup => "release-group",
    Work => "work",
});

browsable!(Genre, "genres", GenreBrowseInc, [], {
    Collection => "collection",
});
browsable!(Instrument, "instruments", InstrumentBrowseInc, [], {
    Collection => "collection",
});
browsable!(Place, "places", PlaceBrowseInc, [], {
    Area => "area",
    Collection => "collection",
});
browsable!(Series, "series", SeriesBrowseInc, [], {
    Collection => "collection",
});
browsable!(Work, "works", WorkBrowseInc, [], {
    Artist => "artist",
    Collection => "collection",
});

/// One page of results.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct Page<T> {
    /// Total number of results.
    pub count: u32,
    /// Offset of this page.
    pub offset: u32,
    /// Items of this page. For releases, may hold fewer than `limit` items
    /// even before the end: always advance the offset by `items.len()`.
    pub items: Vec<T>,
    /// When the search index produced the results (search only).
    pub created: Option<crate::model::Timestamp>,
}

impl<T> Page<T> {
    pub(crate) const fn new_search(
        count: u32,
        offset: u32,
        created: Option<crate::model::Timestamp>,
        items: Vec<T>,
    ) -> Self {
        Self {
            count,
            offset,
            items,
            created,
        }
    }
}

impl<'de, E: Browsable> Deserialize<'de> for Page<E> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct PageVisitor<E>(PhantomData<fn() -> E>);
        impl<'de, E: Browsable> Visitor<'de> for PageVisitor<E> {
            type Value = Page<E>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "a page of {}", E::LIST_KEY)
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Page<E>, A::Error> {
                let (mut count, mut offset, mut items) = (None, None, None);
                while let Some(key) = map.next_key::<std::borrow::Cow<'de, str>>()? {
                    let key = key.as_ref();
                    if key == E::LIST_KEY {
                        items = Some(map.next_value::<Vec<E>>()?);
                    } else if key.strip_suffix("-count") == Some(E::PATH) {
                        count = Some(map.next_value()?);
                    } else if key.strip_suffix("-offset") == Some(E::PATH) {
                        offset = Some(map.next_value()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(Page {
                    count: count
                        .ok_or_else(|| serde::de::Error::missing_field("<entity>-count"))?,
                    offset: offset.unwrap_or(0),
                    items: items.ok_or_else(|| serde::de::Error::missing_field(E::LIST_KEY))?,
                    created: None,
                })
            }
        }
        d.deserialize_map(PageVisitor(PhantomData))
    }
}

impl<E: Browsable + Serialize> Serialize for Page<E> {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut map = s.serialize_map(Some(3))?;
        map.serialize_entry(&format!("{}-count", E::PATH), &self.count)?;
        map.serialize_entry(&format!("{}-offset", E::PATH), &self.offset)?;
        map.serialize_entry(E::LIST_KEY, &self.items)?;
        map.end()
    }
}

/// Browse request. A pure, immutable value.
pub struct Browse<E: Browsable> {
    param: &'static str,
    /// Value of `param`: an MBID, or an editor name.
    value: String,
    inc: IncSet,
    filters: Filters,
    limit: Option<Limit>,
    offset: u32,
    entity: PhantomData<fn() -> E>,
}

impl<E: Browsable> Browse<E> {
    /// Browse `E` linked to `id`.
    #[must_use]
    pub fn by<L>(id: Mbid<L>) -> Self
    where
        E: BrowseBy<L>,
    {
        Self::with_param(<E as BrowseBy<L>>::PARAM, id.to_string())
    }

    fn with_param(param: &'static str, value: String) -> Self {
        Self {
            param,
            value,
            inc: IncSet::default(),
            filters: Filters::default(),
            limit: None,
            offset: 0,
            entity: PhantomData,
        }
    }

    /// Adds an include.
    #[must_use]
    pub fn with(mut self, inc: impl Into<E::BrowseInc>) -> Self {
        self.inc.insert(inc.into());
        self
    }

    /// Page size; without it the API default (25) applies.
    #[must_use]
    pub const fn limit(mut self, limit: Limit) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Offset of the first item.
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = offset;
        self
    }

    /// Offset of the first item.
    #[must_use]
    pub const fn current_offset(&self) -> u32 {
        self.offset
    }

    /// Page size for iterators: `Limit::MAX` unless set (ADR-017).
    pub(crate) fn for_iteration(mut self) -> Self {
        if self.limit.is_none() {
            self.limit = Some(Limit::MAX);
        }
        self
    }
}

impl Browse<Release> {
    /// Releases where the artist appears on a track without being in the
    /// release's artist credit (`track_artist=`).
    #[must_use]
    pub fn by_track_artist(id: Mbid<Artist>) -> Self {
        Self::with_param("track_artist", id.to_string())
    }

    /// Keeps only releases whose release group has this type (`type=`).
    #[must_use]
    pub fn release_group_type(mut self, t: ReleaseGroupType) -> Self {
        self.filters.add_type(t);
        self
    }

    /// Keeps only releases with this status (`status=`).
    #[must_use]
    pub fn release_status(mut self, s: ReleaseStatus) -> Self {
        self.filters.add_status(s);
        self
    }
}

impl Browse<Collection> {
    /// The public collections of an editor (`editor=`).
    #[must_use]
    pub fn by_editor(editor: &EditorName) -> Self {
        Self::with_param("editor", editor.as_str().to_owned())
    }

    /// Adds the editor's private collections (`inc=user-collections`):
    /// the request then requires authentication.
    #[must_use]
    pub fn include_private(self) -> Self {
        self.with(CollectionBrowseInc::UserCollections)
    }
}

impl Browse<ReleaseGroup> {
    /// Keeps only release groups of this type (`type=`).
    #[must_use]
    pub fn release_group_type(mut self, t: ReleaseGroupType) -> Self {
        self.filters.add_type(t);
        self
    }
}

impl<E: Browsable> Clone for Browse<E> {
    fn clone(&self) -> Self {
        Self {
            param: self.param,
            value: self.value.clone(),
            inc: self.inc,
            filters: self.filters.clone(),
            limit: self.limit,
            offset: self.offset,
            entity: PhantomData,
        }
    }
}

impl<E: Browsable> fmt::Debug for Browse<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Browse")
            .field("entity", &E::PATH)
            .field("param", &self.param)
            .field("value", &self.value)
            .field("inc", &self.inc.names().collect::<Vec<_>>())
            .field("filters", &self.filters)
            .field("limit", &self.limit)
            .field("offset", &self.offset)
            .finish()
    }
}

impl<E: Browsable> Endpoint for Browse<E> {
    type Output = Page<E>;

    fn path(&self, out: &mut PathWriter) {
        out.segment(E::PATH);
    }

    fn query(&self, out: &mut QueryWriter) {
        out.pair(self.param, &self.value);
        if !self.inc.is_empty() {
            out.pair_joined("inc", '+', self.inc.names());
        }
        self.filters.write(out);
        if let Some(limit) = self.limit {
            out.pair("limit", &limit.to_string());
        }
        if self.offset > 0 {
            out.pair("offset", &self.offset.to_string());
        }
    }

    fn validate(&self) -> Result<(), Error> {
        self.inc.check(E::BROWSE_RULES)
    }

    fn auth(&self) -> AuthRequirement {
        if self.inc.requires_auth() {
            AuthRequirement::Required
        } else {
            AuthRequirement::None
        }
    }

    fn parse(&self, resp: RawResponse) -> Result<Page<E>, Error> {
        parse_json(&resp)
    }
}

/// First step of `client.browse::<E>()`: exactly one `by` is required.
#[derive(Debug)]
#[must_use = "call `by(id)` to choose the linked entity"]
pub struct BrowseStart<'c, C, E> {
    pub(crate) client: &'c C,
    pub(crate) entity: PhantomData<fn() -> E>,
}

impl<'c, C, E: Browsable> BrowseStart<'c, C, E> {
    /// Chooses the linked entity; the URL parameter follows from `L`.
    pub fn by<L>(self, id: Mbid<L>) -> BrowseBuilder<'c, C, E>
    where
        E: BrowseBy<L>,
    {
        BrowseBuilder {
            client: self.client,
            endpoint: Browse::by(id),
        }
    }
}

impl<'c, C> BrowseStart<'c, C, Collection> {
    /// The public collections of an editor. See [`Browse::by_editor`].
    pub fn by_editor(self, editor: &EditorName) -> BrowseBuilder<'c, C, Collection> {
        BrowseBuilder {
            client: self.client,
            endpoint: Browse::by_editor(editor),
        }
    }
}

impl<'c, C> BrowseStart<'c, C, Release> {
    /// Releases where the artist appears on a track only. See
    /// [`Browse::by_track_artist`].
    pub fn by_track_artist(self, id: Mbid<Artist>) -> BrowseBuilder<'c, C, Release> {
        BrowseBuilder {
            client: self.client,
            endpoint: Browse::by_track_artist(id),
        }
    }
}

/// Second step of `client.browse::<E>()`: options, then `send()`.
#[derive(Debug)]
#[must_use = "a browse does nothing until `send()` is called"]
pub struct BrowseBuilder<'c, C, E: Browsable> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: Browse<E>,
}

impl<C, E: Browsable> BrowseBuilder<'_, C, E> {
    /// Adds an include.
    pub fn with(mut self, inc: impl Into<E::BrowseInc>) -> Self {
        self.endpoint = self.endpoint.with(inc);
        self
    }

    /// Page size.
    pub fn limit(mut self, limit: Limit) -> Self {
        self.endpoint = self.endpoint.limit(limit);
        self
    }

    /// Offset of the first item.
    pub fn offset(mut self, offset: u32) -> Self {
        self.endpoint = self.endpoint.offset(offset);
        self
    }

    /// The pure endpoint value.
    #[must_use]
    pub fn endpoint(self) -> Browse<E> {
        self.endpoint
    }
}

impl<C> BrowseBuilder<'_, C, Release> {
    /// Keeps only releases whose release group has this type.
    pub fn release_group_type(mut self, t: ReleaseGroupType) -> Self {
        self.endpoint = self.endpoint.release_group_type(t);
        self
    }

    /// Keeps only releases with this status.
    pub fn release_status(mut self, s: ReleaseStatus) -> Self {
        self.endpoint = self.endpoint.release_status(s);
        self
    }
}

impl<C> BrowseBuilder<'_, C, Collection> {
    /// Adds the editor's private collections; requires authentication.
    /// See [`Browse::include_private`].
    pub fn include_private(mut self) -> Self {
        self.endpoint = self.endpoint.include_private();
        self
    }
}

impl<C> BrowseBuilder<'_, C, ReleaseGroup> {
    /// Keeps only release groups of this type.
    pub fn release_group_type(mut self, t: ReleaseGroupType) -> Self {
        self.endpoint = self.endpoint.release_group_type(t);
        self
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use crate::endpoint::build_request;

    #[test]
    fn page_decodes_dynamic_keys() {
        let page: Page<Artist> = serde_json::from_str(
            r#"{"artist-count": 2, "artist-offset": 1, "artists": [
                {"id": "5b11f4ce-a62d-471e-81fc-a69a8278c7da", "name": "Nirvana", "sort-name": "Nirvana"}
            ]}"#,
        )
        .unwrap();
        assert_eq!((page.count, page.offset, page.items.len()), (2, 1, 1));
        let again: Page<Artist> =
            serde_json::from_str(&serde_json::to_string(&page).unwrap()).unwrap();
        assert_eq!(again, page);
    }

    /// Phase 2: the list key of series equals its path.
    #[test]
    fn series_and_work_pages() {
        let page: Page<Series> = serde_json::from_str(
            r#"{"series-count": 1, "series-offset": 0, "series": [
                {"id": "08680475-5910-4454-bf74-c8a317366f9e", "name": "S", "disambiguation": ""}
            ]}"#,
        )
        .unwrap();
        assert_eq!((page.count, page.items.len()), (1, 1));
        let page: Page<Work> =
            serde_json::from_str(r#"{"work-count": 300, "work-offset": 25, "works": []}"#).unwrap();
        assert_eq!((page.count, page.offset), (300, 25));
    }

    /// Phase 2 browses: parameter from the identifier's type, own includes.
    #[test]
    fn phase_2_browse_urls() {
        const ID: &str = "00000000-0000-4000-8000-000000000001";
        let settings = crate::config::Settings {
            user_agent: Some(
                crate::config::UserAgent::new("T", "1", crate::config::Contact::email("t@e.org"))
                    .unwrap(),
            ),
            ..crate::config::Settings::default()
        };
        let url = |r: Result<crate::transport::HttpRequest, Error>| r.unwrap().url;
        let base = "https://musicbrainz.org/ws/2";
        let place: Mbid<Place> = ID.parse().unwrap();
        let area: Mbid<Area> = ID.parse().unwrap();
        let artist: Mbid<Artist> = ID.parse().unwrap();
        let event: Mbid<Event> = ID.parse().unwrap();
        let collection: Mbid<Collection> = ID.parse().unwrap();
        assert_eq!(
            url(build_request(
                &settings,
                &Browse::<Event>::by(place).with(EventBrowseInc::Aliases)
            )),
            format!("{base}/event?place={ID}&inc=aliases&fmt=json")
        );
        assert_eq!(
            url(build_request(&settings, &Browse::<Event>::by(event))),
            format!("{base}/event?event={ID}&fmt=json")
        );
        assert_eq!(
            url(build_request(&settings, &Browse::<Place>::by(area))),
            format!("{base}/place?area={ID}&fmt=json")
        );
        assert_eq!(
            url(build_request(
                &settings,
                &Browse::<Work>::by(artist).with(WorkBrowseInc::from(super::super::Rel::Recording))
            )),
            format!("{base}/work?artist={ID}&inc=recording-rels&fmt=json")
        );
        for (got, path) in [
            (
                url(build_request(&settings, &Browse::<Area>::by(collection))),
                "area",
            ),
            (
                url(build_request(&settings, &Browse::<Genre>::by(collection))),
                "genre",
            ),
            (
                url(build_request(
                    &settings,
                    &Browse::<Instrument>::by(collection),
                )),
                "instrument",
            ),
            (
                url(build_request(&settings, &Browse::<Series>::by(collection))),
                "series",
            ),
        ] {
            assert_eq!(got, format!("{base}/{path}?collection={ID}&fmt=json"));
        }
    }

    #[test]
    fn collections_by_entity_and_by_editor() {
        const ID: &str = "00000000-0000-4000-8000-000000000001";
        let mut settings = crate::config::Settings {
            user_agent: Some(
                crate::config::UserAgent::new("T", "1", crate::config::Contact::email("t@e.org"))
                    .unwrap(),
            ),
            ..crate::config::Settings::default()
        };
        let base = "https://musicbrainz.org/ws/2";
        let rg: Mbid<ReleaseGroup> = ID.parse().unwrap();
        assert_eq!(
            build_request(&settings, &Browse::<Collection>::by(rg))
                .unwrap()
                .url,
            format!("{base}/collection?release-group={ID}&fmt=json")
        );
        let editor: EditorName = "Some Editor/2".parse().unwrap();
        let public = Browse::<Collection>::by_editor(&editor);
        let request = build_request(&settings, &public).unwrap();
        assert_eq!(
            request.url,
            format!("{base}/collection?editor=Some%20Editor%2F2&fmt=json")
        );
        assert!(crate::endpoint::auth_of(&settings, &public).is_none());
        // Private collections need a token, checked before sending.
        let private = public.include_private();
        assert!(build_request(&settings, &private).is_err());
        settings.auth = Some(crate::auth::Auth::fixed(crate::config::SecretString::new(
            "t",
        )));
        let request = build_request(&settings, &private).unwrap();
        assert_eq!(
            request.url,
            format!("{base}/collection?editor=Some%20Editor%2F2&inc=user-collections&fmt=json")
        );
        assert!(crate::endpoint::auth_of(&settings, &private).is_some());
    }

    #[test]
    fn url_is_derived_from_the_id_type() {
        let usa: Mbid<Area> = "489ce91b-6658-3307-9877-795b68554c98".parse().unwrap();
        let ep = Browse::<Artist>::by(usa).limit(Limit::of::<5>()).offset(10);
        let settings = crate::config::Settings {
            user_agent: Some(
                crate::config::UserAgent::new("T", "1", crate::config::Contact::email("t@e.org"))
                    .unwrap(),
            ),
            ..crate::config::Settings::default()
        };
        assert_eq!(
            build_request(&settings, &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/artist?area=489ce91b-6658-3307-9877-795b68554c98&limit=5&offset=10&fmt=json"
        );
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        let releases = Browse::<Release>::by(nirvana)
            .with(ReleaseBrowseInc::Media)
            .release_status(ReleaseStatus::Official)
            .release_group_type(ReleaseGroupType::Album)
            .release_group_type(ReleaseGroupType::Ep);
        assert_eq!(
            build_request(&settings, &releases).unwrap().url,
            "https://musicbrainz.org/ws/2/release?artist=5b11f4ce-a62d-471e-81fc-a69a8278c7da&inc=media&type=album|ep&status=official&fmt=json"
        );
        let track_artist = Browse::<Release>::by_track_artist(nirvana);
        assert!(
            build_request(&settings, &track_artist)
                .unwrap()
                .url
                .contains("?track_artist=5b11")
        );
        let isrcs = Browse::<Release>::by(nirvana).with(ReleaseBrowseInc::Isrcs);
        assert!(build_request(&settings, &isrcs).is_err());
    }
}
