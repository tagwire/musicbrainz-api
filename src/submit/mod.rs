//! Submissions (feature `submit`): tags, ratings, barcodes, ISRCs, and
//! collection contents.
//!
//! Every submission needs an OAuth2 token with the matching scope, and is
//! checked locally before anything is sent. The `client` parameter
//! MusicBrainz requires is taken from the User-Agent
//! ([`UserAgent::submission_client`](crate::config::UserAgent::submission_client)).
//!
//! | Submission | Type | Scope |
//! |---|---|---|
//! | Tag votes | [`TagVotes`] | `tag` |
//! | Replace the user's upvoted tags | [`TagReplacement`] | `tag` |
//! | Ratings | [`Ratings`] | `rating` |
//! | Release barcodes (an edit) | [`Barcodes`] | `submit_barcode` |
//! | Recording ISRCs (an edit) | [`Isrcs`] | `submit_isrc` |
//! | Collection contents | `add_to_collection`, `remove_from_collection` | `collection` |
//!
//! An application registered on MetaBrainz asks for the same scopes with a
//! `musicbrainz:` prefix (`musicbrainz:tag`…). Barcodes and ISRCs open
//! edits, which need an account with a verified e-mail address.
//!
//! Submissions are not retried after a network failure once the request
//! may have reached the server (`POST` is not idempotent); a rate-limit
//! refusal (`503` or `429`) is retried, as MusicBrainz refuses it before
//! processing. A proxy between the client and the server that answers
//! `503` after forwarding the request breaks that assumption: a barcode
//! or ISRC submission could then open the same edit twice. Talk to
//! musicbrainz.org directly, or through a proxy that only answers `503`
//! for requests it did not forward.

mod xml;

use std::fmt;
use std::ops::Range;

use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter};
use crate::error::{Error, from_status};
use crate::ids::{Gtin, Isrc, Mbid, MbidKind};
use crate::model::{
    Area, Artist, Collection, Event, Genre, Instrument, Label, Place, Recording, Release,
    ReleaseGroup, Series, Work,
};
use crate::transport::{Body, Method, RawResponse};

use xml::XmlWriter;

mod sealed {
    pub trait Sealed {}
}

/// Entities that can be tagged.
///
/// Sealed: implemented for the entity types MusicBrainz accepts.
pub trait Taggable: MbidKind + sealed::Sealed {}

/// Entities that can be rated.
///
/// Sealed: implemented for the entity types MusicBrainz accepts.
pub trait Ratable: MbidKind + sealed::Sealed {}

/// Entities a collection can hold.
///
/// Sealed: implemented for the entity types MusicBrainz accepts.
pub trait Collectable: MbidKind + sealed::Sealed {
    /// Path segment of the collection's content, e.g. `"release-groups"`.
    #[doc(hidden)]
    const PLURAL: &'static str;
}

/// A request that changes data: submitted with `client.submit(&…)`.
///
/// Sealed: the submissions are the types of this module.
pub trait Submission: Endpoint<Output = ()> + sealed::Sealed {}

macro_rules! entities {
    ($($ty:ty: $plural:literal $(, $cap:ident)*;)*) => {$(
        impl sealed::Sealed for $ty {}
        impl Collectable for $ty {
            const PLURAL: &'static str = $plural;
        }
        $(impl $cap for $ty {})*
    )*};
}

entities! {
    Area: "areas", Taggable;
    Artist: "artists", Taggable, Ratable;
    Event: "events", Taggable, Ratable;
    Genre: "genres";
    Instrument: "instruments", Taggable, Ratable;
    Label: "labels", Taggable, Ratable;
    Place: "places", Taggable;
    Recording: "recordings", Taggable, Ratable;
    Release: "releases", Taggable;
    ReleaseGroup: "release-groups", Taggable, Ratable;
    Series: "series", Taggable;
    Work: "works", Taggable, Ratable;
}

/// An entity of any kind, as the XML body names it.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Target {
    kind: &'static str,
    id: uuid::Uuid,
}

impl Target {
    fn of<E: MbidKind>(id: Mbid<E>) -> Self {
        Self {
            kind: E::URL_SEGMENT,
            id: *id.as_uuid(),
        }
    }
}

impl fmt::Debug for Target {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind, self.id.hyphenated())
    }
}

/// Entries grouped by entity, in first-seen order; the same entity given
/// twice shares one element.
#[derive(Debug, Clone)]
struct ByEntity<T>(Vec<(Target, T)>);

impl<T> Default for ByEntity<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T: Default> ByEntity<T> {
    /// Changes the value of an entity, created empty if new.
    fn update(&mut self, target: Target, change: impl FnOnce(&mut T)) {
        if let Some((_, v)) = self.0.iter_mut().find(|(t, _)| *t == target) {
            change(v);
        } else {
            let mut v = T::default();
            change(&mut v);
            self.0.push((target, v));
        }
    }
}

impl<T> ByEntity<T> {
    fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Writes `<kind-list><kind id="…">…</kind></kind-list>` per entity
    /// kind, kinds in first-seen order.
    fn write(&self, w: &mut XmlWriter, mut body: impl FnMut(&mut XmlWriter, &T)) {
        let mut kinds: Vec<&'static str> = Vec::new();
        for (t, _) in &self.0 {
            if !kinds.contains(&t.kind) {
                kinds.push(t.kind);
            }
        }
        for kind in kinds {
            let list = format!("{kind}-list");
            w.open(&list, &[]);
            for (t, v) in self.0.iter().filter(|(t, _)| t.kind == kind) {
                w.open(kind, &[("id", &t.id.hyphenated().to_string())]);
                body(w, v);
                w.close(kind);
            }
            w.close(&list);
        }
    }
}

fn nothing_to_submit() -> Error {
    Error::InvalidInput {
        what: crate::error::InputKind::Submission,
        reason: "nothing to submit".to_owned(),
    }
}

fn parse_unit(resp: &RawResponse) -> Result<(), Error> {
    if (200..300).contains(&resp.status) {
        Ok(())
    } else {
        Err(from_status(resp))
    }
}

fn xml_body(w: XmlWriter) -> Body {
    Body {
        content_type: "application/xml; charset=UTF-8",
        bytes: w.finish(),
    }
}

/// Endpoint plumbing shared by the `POST` submissions.
macro_rules! post_submission {
    ($ty:ty, $path:literal) => {
        impl sealed::Sealed for $ty {}
        impl Submission for $ty {}

        impl Endpoint for $ty {
            type Output = ();

            fn method(&self) -> Method {
                Method::Post
            }

            fn path(&self, out: &mut PathWriter) {
                out.segment($path);
            }

            fn query(&self, _: &mut QueryWriter) {}

            fn body(&self) -> Option<Body> {
                Some(xml_body(self.xml()))
            }

            fn submission(&self) -> bool {
                true
            }

            fn auth(&self) -> AuthRequirement {
                AuthRequirement::Required
            }

            fn validate(&self) -> Result<(), Error> {
                self.check()
            }

            fn parse(&self, resp: RawResponse) -> Result<(), Error> {
                parse_unit(&resp)
            }
        }
    };
}

/// A vote on a tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Vote {
    Up,
    Down,
    Withdraw,
}

impl Vote {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Up => "upvote",
            Self::Down => "downvote",
            Self::Withdraw => "withdraw",
        }
    }
}

/// Checks a tag name as MusicBrainz will: not empty once trimmed, and no
/// comma unless the tag is withdrawn (old tags may hold commas).
fn check_tag(name: &str, withdraw: bool) -> Result<(), Error> {
    let reason = if name.trim().is_empty() {
        "a tag name cannot be empty"
    } else if name.contains(',') && !withdraw {
        "a tag name cannot contain a comma; give each tag separately"
    } else {
        return Ok(());
    };
    Err(Error::InvalidInput {
        what: crate::error::InputKind::Tag,
        reason: format!("{reason} (`{name}`)"),
    })
}

/// Votes on tags: each tag named is upvoted, downvoted or withdrawn; the
/// user's other tags are left as they are (`POST /tag`, scope `tag`).
///
/// Genres are tags: upvoting `rock` votes for the genre.
///
/// ```
/// # fn demo(client: &musicbrainz_api_ureq::BlockingClient) -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::prelude::*;
/// use musicbrainz_api::submit::TagVotes;
///
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// client.submit(
///     &TagVotes::new()
///         .upvote(nirvana, ["grunge", "rock"])
///         .withdraw(nirvana, ["seattle"]),
/// )?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct TagVotes {
    entries: ByEntity<Vec<(String, Vote)>>,
}

impl TagVotes {
    /// No votes yet.
    pub fn new() -> Self {
        Self::default()
    }

    fn vote<E: Taggable>(
        mut self,
        id: Mbid<E>,
        tags: impl IntoIterator<Item = impl Into<String>>,
        vote: Vote,
    ) -> Self {
        self.entries.update(Target::of(id), |entry| {
            for tag in tags {
                let tag = tag.into();
                entry.retain(|(t, _)| *t != tag);
                entry.push((tag, vote));
            }
        });
        self
    }

    /// Upvotes these tags on an entity (adds them to the user's tags).
    pub fn upvote<E: Taggable>(
        self,
        id: Mbid<E>,
        tags: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.vote(id, tags, Vote::Up)
    }

    /// Downvotes these tags on an entity.
    pub fn downvote<E: Taggable>(
        self,
        id: Mbid<E>,
        tags: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.vote(id, tags, Vote::Down)
    }

    /// Withdraws the user's vote, up or down, on these tags.
    pub fn withdraw<E: Taggable>(
        self,
        id: Mbid<E>,
        tags: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.vote(id, tags, Vote::Withdraw)
    }

    fn check(&self) -> Result<(), Error> {
        if self.entries.0.iter().all(|(_, tags)| tags.is_empty()) {
            return Err(nothing_to_submit());
        }
        for (_, tags) in &self.entries.0 {
            for (name, vote) in tags {
                check_tag(name, *vote == Vote::Withdraw)?;
            }
        }
        Ok(())
    }

    fn xml(&self) -> XmlWriter {
        let mut w = XmlWriter::metadata();
        let entries = ByEntity(
            self.entries
                .0
                .iter()
                .filter(|(_, tags)| !tags.is_empty())
                .cloned()
                .collect(),
        );
        entries.write(&mut w, |w, tags| {
            w.open("user-tag-list", &[]);
            for (name, vote) in tags {
                w.open("user-tag", &[("vote", vote.as_str())]);
                w.text_element("name", name);
                w.close("user-tag");
            }
            w.close("user-tag-list");
        });
        w
    }
}

post_submission!(TagVotes, "tag");

/// Replaces the user's upvoted tags on each entity given: the tags listed
/// are upvoted, and every other tag the user had upvoted there is
/// withdrawn (`POST /tag` without votes, scope `tag`). Downvotes stay.
///
/// This is the API's default behaviour when no vote is given; it is a type
/// of its own here so that it is never chosen by accident. To add or remove
/// a few tags, use [`TagVotes`].
///
/// ```
/// # fn demo(client: &musicbrainz_api_ureq::BlockingClient) -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::prelude::*;
/// use musicbrainz_api::submit::TagReplacement;
///
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// // The user's upvoted tags on Nirvana become exactly these two.
/// client.submit(&TagReplacement::new().set(nirvana, ["grunge", "rock"]))?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct TagReplacement {
    entries: ByEntity<Vec<String>>,
}

impl TagReplacement {
    /// No entity yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// The user's upvoted tags on this entity become exactly `tags`; an
    /// empty list withdraws them all. Setting the same entity again
    /// replaces the earlier list.
    pub fn set<E: Taggable>(
        mut self,
        id: Mbid<E>,
        tags: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.entries.update(Target::of(id), |entry| {
            entry.clear();
            for tag in tags {
                let tag = tag.into();
                if !entry.contains(&tag) {
                    entry.push(tag);
                }
            }
        });
        self
    }

    fn check(&self) -> Result<(), Error> {
        if self.entries.is_empty() {
            return Err(nothing_to_submit());
        }
        for (_, tags) in &self.entries.0 {
            for name in tags {
                check_tag(name, false)?;
            }
        }
        Ok(())
    }

    fn xml(&self) -> XmlWriter {
        let mut w = XmlWriter::metadata();
        self.entries.write(&mut w, |w, tags| {
            w.open("user-tag-list", &[]);
            for name in tags {
                w.open("user-tag", &[]);
                w.text_element("name", name);
                w.close("user-tag");
            }
            w.close("user-tag-list");
        });
        w
    }
}

post_submission!(TagReplacement, "tag");

/// Ratings, from 0 to 100 (`POST /rating`, scope `rating`). The website
/// shows them as 0 to 5 stars: one star is 20. A rating of 0 removes the
/// user's rating.
///
/// ```
/// # fn demo(client: &musicbrainz_api_ureq::BlockingClient) -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::prelude::*;
/// use musicbrainz_api::submit::Ratings;
///
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// client.submit(&Ratings::new().rate(nirvana, 80))?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Ratings {
    entries: ByEntity<u8>,
}

impl Ratings {
    /// No rating yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Rates an entity, from 0 to 100; a value above 100 is refused before
    /// sending. Rating the same entity again replaces the value.
    pub fn rate<E: Ratable>(mut self, id: Mbid<E>, value: u8) -> Self {
        self.entries.update(Target::of(id), |v| *v = value);
        self
    }

    /// Removes the user's rating of an entity (a rating of 0).
    pub fn remove<E: Ratable>(self, id: Mbid<E>) -> Self {
        self.rate(id, 0)
    }

    fn check(&self) -> Result<(), Error> {
        if self.entries.is_empty() {
            return Err(nothing_to_submit());
        }
        match self.entries.0.iter().find(|(_, v)| *v > 100) {
            Some((t, v)) => Err(Error::InvalidInput {
                what: crate::error::InputKind::Rating,
                reason: format!("{v} for {t:?} is above 100"),
            }),
            None => Ok(()),
        }
    }

    fn xml(&self) -> XmlWriter {
        let mut w = XmlWriter::metadata();
        self.entries.write(&mut w, |w, value| {
            w.text_element("user-rating", &value.to_string());
        });
        w
    }
}

post_submission!(Ratings, "rating");

/// Release barcodes (`POST /release`, scope `submit_barcode`).
///
/// Each barcode opens an edit, voted on by other editors: it needs an
/// account with a verified e-mail address. A release that already has this
/// barcode is skipped by the server.
///
/// ```
/// # fn demo(client: &musicbrainz_api_ureq::BlockingClient) -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::ids::Gtin;
/// use musicbrainz_api::model::Release;
/// use musicbrainz_api::prelude::*;
/// use musicbrainz_api::submit::Barcodes;
///
/// let release: Mbid<Release> = "b52a8f31-b5ab-34e9-92f4-f5b7110220f0".parse()?;
/// let barcode: Gtin = "5099749534728".parse()?;
/// client.submit(
///     &Barcodes::new()
///         .set(release, barcode)
///         .edit_note("Barcode read from the back cover"),
/// )?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Barcodes {
    entries: ByEntity<Option<Gtin>>,
    note: Option<String>,
}

impl Barcodes {
    /// No barcode yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the barcode of a release. Setting the same release again
    /// replaces the barcode.
    pub fn set(mut self, release: Mbid<Release>, barcode: Gtin) -> Self {
        self.entries
            .update(Target::of(release), |v| *v = Some(barcode));
        self
    }

    /// A note for the edit, shown to the voters.
    pub fn edit_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    fn check(&self) -> Result<(), Error> {
        if self.entries.is_empty() {
            return Err(nothing_to_submit());
        }
        Ok(())
    }

    fn xml(&self) -> XmlWriter {
        let mut w = XmlWriter::metadata();
        if let Some(note) = &self.note {
            w.text_element("edit-note", note);
        }
        self.entries.write(&mut w, |w, barcode| {
            if let Some(b) = barcode {
                w.text_element("barcode", b.as_str());
            }
        });
        w
    }
}

post_submission!(Barcodes, "release");

/// Recording ISRCs (`POST /recording`, scope `submit_isrc`).
///
/// The ISRCs open edits (one per 100 ISRCs), applied without a vote: it
/// needs an account with a verified e-mail address. ISRCs are only added;
/// removing one is an edit made on the website.
///
/// ```
/// # fn demo(client: &musicbrainz_api_ureq::BlockingClient) -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::ids::Isrc;
/// use musicbrainz_api::model::Recording;
/// use musicbrainz_api::prelude::*;
/// use musicbrainz_api::submit::Isrcs;
///
/// let recording: Mbid<Recording> = "fcbcdc39-8851-4efc-a02a-ab0e13be224f".parse()?;
/// let isrc: Isrc = "USGF19942501".parse()?;
/// client.submit(&Isrcs::new().add(recording, isrc))?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone, Default)]
#[must_use]
pub struct Isrcs {
    entries: ByEntity<Vec<Isrc>>,
    note: Option<String>,
}

impl Isrcs {
    /// No ISRC yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds an ISRC to a recording.
    pub fn add(mut self, recording: Mbid<Recording>, isrc: Isrc) -> Self {
        self.entries.update(Target::of(recording), |entry| {
            if !entry.contains(&isrc) {
                entry.push(isrc);
            }
        });
        self
    }

    /// A note for the edits.
    pub fn edit_note(mut self, note: impl Into<String>) -> Self {
        self.note = Some(note.into());
        self
    }

    fn check(&self) -> Result<(), Error> {
        if self.entries.is_empty() {
            return Err(nothing_to_submit());
        }
        Ok(())
    }

    fn xml(&self) -> XmlWriter {
        let mut w = XmlWriter::metadata();
        if let Some(note) = &self.note {
            w.text_element("edit-note", note);
        }
        self.entries.write(&mut w, |w, isrcs| {
            let count = isrcs.len().to_string();
            w.open("isrc-list", &[("count", &count)]);
            for isrc in isrcs {
                w.empty("isrc", &[("id", isrc.as_str())]);
            }
            w.close("isrc-list");
        });
        w
    }
}

post_submission!(Isrcs, "recording");

/// Most entities per collection request (MusicBrainz documents about 400).
pub const MAX_COLLECTION_ITEMS_PER_REQUEST: usize = 400;

/// Longest URL of a collection request (MusicBrainz documents 16 KiB).
const MAX_URL_LEN: usize = 16 * 1024;

/// One request that adds entities to a collection (`PUT`) or removes them
/// (`DELETE`), scope `collection`. Built by `add_to_collection` and
/// `remove_from_collection`, which split a long list into several requests.
///
/// MusicBrainz ignores identifiers it does not know, and adding an entity
/// already held is not an error.
#[derive(Debug, Clone)]
pub struct CollectionEdit {
    collection: Mbid<Collection>,
    plural: &'static str,
    ids: Vec<uuid::Uuid>,
    method: Method,
}

impl CollectionEdit {
    fn new<E: Collectable>(collection: Mbid<Collection>, ids: &[Mbid<E>], method: Method) -> Self {
        Self {
            collection,
            plural: E::PLURAL,
            ids: ids.iter().map(|id| *id.as_uuid()).collect(),
            method,
        }
    }
}

impl sealed::Sealed for CollectionEdit {}
impl Submission for CollectionEdit {}

impl Endpoint for CollectionEdit {
    type Output = ();

    fn method(&self) -> Method {
        self.method
    }

    fn path(&self, out: &mut PathWriter) {
        let ids = self
            .ids
            .iter()
            .map(|id| id.hyphenated().to_string())
            .collect::<Vec<_>>()
            .join(";");
        out.segment("collection")
            .segment(&self.collection.to_string())
            .segment(self.plural)
            .segment(&ids);
    }

    fn query(&self, _: &mut QueryWriter) {}

    fn submission(&self) -> bool {
        true
    }

    fn auth(&self) -> AuthRequirement {
        AuthRequirement::Required
    }

    fn validate(&self) -> Result<(), Error> {
        if self.ids.is_empty() {
            return Err(nothing_to_submit());
        }
        if self.ids.len() > MAX_COLLECTION_ITEMS_PER_REQUEST {
            return Err(Error::InvalidInput {
                what: crate::error::InputKind::CollectionRequest,
                reason: format!(
                    "{} entities, more than {MAX_COLLECTION_ITEMS_PER_REQUEST}",
                    self.ids.len()
                ),
            });
        }
        Ok(())
    }

    fn parse(&self, resp: RawResponse) -> Result<(), Error> {
        parse_unit(&resp)
    }
}

/// Splits a collection change into requests of at most
/// [`MAX_COLLECTION_ITEMS_PER_REQUEST`] entities and a 16 KiB URL. Each
/// request is built once here, so a missing token or User-Agent fails
/// before anything is sent.
pub(crate) fn plan_collection_edit<E: Collectable>(
    settings: &crate::config::Settings,
    collection: Mbid<Collection>,
    ids: &[Mbid<E>],
    method: Method,
) -> Result<Vec<(Range<usize>, CollectionEdit)>, Error> {
    let mut plan = Vec::new();
    let mut start = 0;
    while start < ids.len() {
        let mut end = ids
            .len()
            .min(start.saturating_add(MAX_COLLECTION_ITEMS_PER_REQUEST));
        loop {
            let chunk = ids.get(start..end).unwrap_or_default();
            let edit = CollectionEdit::new(collection, chunk, method);
            let url_len = crate::endpoint::build_request(settings, &edit)?.url.len();
            if url_len <= MAX_URL_LEN {
                plan.push((start..end, edit));
                break;
            }
            // 37 bytes per identifier (36 and a `;`).
            let excess = url_len.saturating_sub(MAX_URL_LEN).div_ceil(37);
            let shorter = end.saturating_sub(excess.max(1));
            if shorter <= start {
                return Err(Error::InvalidInput {
                    what: crate::error::InputKind::CollectionRequest,
                    reason: "the URL exceeds 16 KiB even with one entity".to_owned(),
                });
            }
            end = shorter;
        }
        start = end;
    }
    Ok(plan)
}

/// What became of a collection change sent in several requests.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct BatchOutcome {
    /// Number of entities whose request succeeded.
    pub succeeded: usize,
    /// Requests that failed: the positions of their entities in the list
    /// given, and the error.
    pub failed: Vec<(Range<usize>, Error)>,
}

impl BatchOutcome {
    /// Whether every request succeeded.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.failed.is_empty()
    }

    pub(crate) fn record(&mut self, range: Range<usize>, result: Result<(), Error>) {
        match result {
            Ok(()) => self.succeeded = self.succeeded.saturating_add(range.len()),
            Err(e) => self.failed.push((range, e)),
        }
    }
}

#[cfg(test)]
mod tests;
