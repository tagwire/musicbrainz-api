//! Browse: `GET /ws/2/<entity>?<linked>=<mbid>&limit&offset` (ADR-013).
//!
//! Phase 0 prototype: validates the `browse::<E>().by(id)` ergonomics on
//! artists browsed by area. Pagination iterators arrive in phase 1.

use std::fmt;
use std::marker::PhantomData;

use serde::de::{IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::Limit;
use super::include::Entity;
use crate::endpoint::{Endpoint, PathWriter, QueryWriter, parse_json};
use crate::error::Error;
use crate::ids::{AnyMbid, Collection, Mbid};
use crate::model::{Area, Artist};
use crate::transport::RawResponse;

/// Entities that can be browsed. Sealed (through [`Entity`]).
pub trait Browsable: Entity {
    /// Key of the list in a page, e.g. `"artists"`.
    const LIST_KEY: &'static str;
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

impl Browsable for Artist {
    const LIST_KEY: &'static str = "artists";
}

// Phase 0: two pairs of the reference table; the full table comes in phase 1.
impl BrowseBy<Area> for Artist {
    const PARAM: &'static str = "area";
}
impl BrowseBy<Collection> for Artist {
    const PARAM: &'static str = "collection";
}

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
    id: AnyMbid,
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
        Self {
            param: <E as BrowseBy<L>>::PARAM,
            id: id.erase(),
            limit: None,
            offset: 0,
            entity: PhantomData,
        }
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
}

impl<E: Browsable> Clone for Browse<E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<E: Browsable> Copy for Browse<E> {}

impl<E: Browsable> fmt::Debug for Browse<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Browse")
            .field("entity", &E::PATH)
            .field("param", &self.param)
            .field("id", &self.id)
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
        out.pair(self.param, &self.id.to_string());
        if let Some(limit) = self.limit {
            out.pair("limit", &limit.to_string());
        }
        if self.offset > 0 {
            out.pair("offset", &self.offset.to_string());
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

/// Second step of `client.browse::<E>()`: options, then `send()`.
#[derive(Debug)]
#[must_use = "a browse does nothing until `send()` is called"]
pub struct BrowseBuilder<'c, C, E: Browsable> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: Browse<E>,
}

impl<C, E: Browsable> BrowseBuilder<'_, C, E> {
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
    }
}
