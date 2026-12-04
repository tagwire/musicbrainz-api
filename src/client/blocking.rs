//! Blocking client and driver.

use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use super::builder::{Blocking, ClientBuilder, HasUserAgent};
use crate::config::{ConfigError, ThrottleStats};
use crate::endpoint::{Endpoint, auth_of, build_request};
use crate::error::Error;
use crate::ids::Mbid;
use crate::pipeline::{Call, Clock, Event, Shared, Step};
use crate::query::{
    Browsable, BrowseBuilder, BrowseStart, ByCode, ByCodeBuilder, ByUrlsBuilder, DiscIdResult,
    DiscLookup, DiscLookupBuilder, Entity, GenreNamesBuilder, GenresBuilder, Lookup, LookupBuilder,
    LookupCode, Page, PagedEndpoint, Paginator, Search, SearchBuilder, SearchPage, SearchQuery,
    Searchable,
};
use crate::transport::BlockingTransport;

macro_rules! blocking_client_doc {
    ($item:item) => {
        /// Blocking client. Cheap to clone; clones share their configuration.
        ///
        /// The rate limiter belongs to the process (ADR-014): every client
        /// of the same host, blocking or async, shares it.
        ///
        /// ```no_run
        /// # #[cfg(feature = "ureq")]
        /// # fn main() -> Result<(), musicbrainz_api::Error> {
        /// use musicbrainz_api::prelude::*;
        ///
        /// let client = BlockingClient::builder()
        ///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        ///     .build()?;
        /// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
        /// let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send()?;
        /// # Ok(())
        /// # }
        /// # #[cfg(not(feature = "ureq"))]
        /// # fn main() {}
        /// ```
        $item
    };
}

#[cfg(feature = "ureq")]
blocking_client_doc! {
    pub struct BlockingClient<T: BlockingTransport = crate::transport::UreqTransport> {
        shared: Arc<Shared>,
        transport: Arc<T>,
        /// Shorter deadline of this handle (`with_deadline`), if any.
        deadline: Option<Duration>,
    }
}

#[cfg(not(feature = "ureq"))]
blocking_client_doc! {
    pub struct BlockingClient<T: BlockingTransport> {
        shared: Arc<Shared>,
        transport: Arc<T>,
        /// Shorter deadline of this handle (`with_deadline`), if any.
        deadline: Option<Duration>,
    }
}

#[cfg(feature = "ureq")]
impl BlockingClient {
    /// Builder of a client using [`UreqTransport`](crate::transport::UreqTransport)
    /// (or another transport via `.transport(…)`).
    pub fn builder() -> ClientBuilder<Blocking> {
        ClientBuilder::blocking()
    }
}

#[cfg(feature = "ureq")]
impl ClientBuilder<Blocking, super::builder::DefaultTransport, HasUserAgent> {
    /// Builds the client with the default `ureq` transport.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] if the settings are inconsistent.
    pub fn build(self) -> Result<BlockingClient, ConfigError> {
        self.transport(crate::transport::UreqTransport::new())
            .build()
    }
}

impl<T: BlockingTransport> ClientBuilder<Blocking, T, HasUserAgent> {
    /// Builds the client.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] if the settings are inconsistent.
    pub fn build(self) -> Result<BlockingClient<T>, ConfigError> {
        self.settings.validate()?;
        Ok(BlockingClient {
            shared: Arc::new(Shared::new(self.settings)),
            transport: Arc::new(self.transport),
            deadline: None,
        })
    }
}

impl<T: BlockingTransport> Clone for BlockingClient<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            transport: Arc::clone(&self.transport),
            deadline: self.deadline,
        }
    }
}

impl<T: BlockingTransport> std::fmt::Debug for BlockingClient<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BlockingClient")
            .field("settings", &self.shared.settings)
            .finish_non_exhaustive()
    }
}

impl<T: BlockingTransport> BlockingClient<T> {
    /// Executes any endpoint through the processing chain (limiter,
    /// retries, redirects, parsing).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn execute<E: Endpoint + ?Sized>(&self, ep: &E) -> Result<E::Output, Error> {
        let request = build_request(&self.shared.settings, ep)?;
        let max_body = self.shared.settings.max_body;
        let limit = self.call_deadline();
        let mut call = Call::new(
            Arc::clone(&self.shared),
            request,
            auth_of(&self.shared.settings, ep),
            Instant::now(),
            limit,
        );
        let mut event = Event::Ready;
        loop {
            // The thread sleeps on the system clock, which the core reads too.
            match call.advance(event, Clock::at(Instant::now())) {
                Step::Wait(d) => {
                    std::thread::sleep(d);
                    event = Event::Ready;
                }
                Step::Send(req, timeouts) => {
                    event = match self.transport.send(req, &timeouts, max_body) {
                        Ok(resp) => Event::Response(resp),
                        Err(e) => Event::TransportError(e),
                    };
                }
                Step::Done(result) => return ep.parse(result?),
            }
        }
    }

    /// Lookup by MBID.
    pub fn lookup<E: Entity>(&self, id: Mbid<E>) -> LookupBuilder<'_, Self, E> {
        LookupBuilder {
            client: self,
            endpoint: Lookup::new(id),
        }
    }

    /// Recordings holding an ISRC (empty if none). No pagination.
    pub fn by_isrc(&self, isrc: crate::ids::Isrc) -> ByCodeBuilder<'_, Self, crate::ids::Isrc> {
        ByCodeBuilder {
            client: self,
            endpoint: ByCode::new(isrc),
        }
    }

    /// Works holding an ISWC (empty if none). No pagination.
    pub fn by_iswc(&self, iswc: crate::ids::Iswc) -> ByCodeBuilder<'_, Self, crate::ids::Iswc> {
        ByCodeBuilder {
            client: self,
            endpoint: ByCode::new(iswc),
        }
    }

    /// URLs known to MusicBrainz among these (unknown ones are left out),
    /// in requests of 100 URLs.
    pub fn by_urls(
        &self,
        urls: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> ByUrlsBuilder<'_, Self> {
        ByUrlsBuilder {
            client: self,
            resources: urls.into_iter().map(|u| u.as_ref().to_owned()).collect(),
            inc: Vec::new(),
        }
    }

    /// What MusicBrainz knows of a disc ID: the disc and its releases, a
    /// CD stub, or (with `.toc(…)`) the releases with a matching layout.
    pub fn by_disc_id(&self, id: crate::ids::DiscId) -> DiscLookupBuilder<'_, Self> {
        DiscLookupBuilder {
            client: self,
            endpoint: DiscLookup::by_disc_id(id),
        }
    }

    /// Releases whose track layout matches a table of contents (fuzzy).
    pub fn by_toc(&self, toc: crate::ids::Toc) -> DiscLookupBuilder<'_, Self> {
        DiscLookupBuilder {
            client: self,
            endpoint: DiscLookup::by_toc(toc),
        }
    }

    /// The description of a collection (name, owner, kind, size). Its
    /// content is browsed: `client.browse::<Release>().by(id)`.
    pub fn collection(
        &self,
        id: Mbid<crate::model::Collection>,
    ) -> LookupBuilder<'_, Self, crate::model::Collection> {
        self.lookup(id)
    }

    /// The public collections of an editor, page by page;
    /// `.include_private()` adds the private ones (authentication required).
    pub fn collections_of(
        &self,
        editor: &crate::ids::EditorName,
    ) -> BrowseBuilder<'_, Self, crate::model::Collection> {
        self.browse::<crate::model::Collection>().by_editor(editor)
    }

    /// Every genre, sorted by name: one page with `send()`, or all of them
    /// with `pages()` / `items()`.
    pub fn genres(&self) -> GenresBuilder<'_, Self> {
        GenresBuilder {
            client: self,
            endpoint: crate::query::AllGenres::new(),
        }
    }

    /// The names of every genre, in a single text request.
    pub const fn genre_names(&self) -> GenreNamesBuilder<'_, Self> {
        GenreNamesBuilder { client: self }
    }

    /// Browse: `client.browse::<Artist>().by(area_id)`. Exactly one `by`
    /// is required; the URL parameter follows from the identifier's type.
    ///
    /// ```no_run
    /// # #[cfg(feature = "ureq")]
    /// # fn main() -> Result<(), musicbrainz_api::Error> {
    /// use musicbrainz_api::model::Release;
    /// use musicbrainz_api::prelude::*;
    ///
    /// # let client = BlockingClient::builder()
    /// #     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    /// #     .build()?;
    /// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    /// // One page.
    /// let page = client.browse::<Release>().by(nirvana).limit(Limit::MAX).send()?;
    /// println!("{} of {} releases", page.items.len(), page.count);
    /// // Every release, fetching the next pages on demand.
    /// for release in client.browse::<Release>().by(nirvana).items() {
    ///     println!("{}", release?.title);
    /// }
    /// # Ok(())
    /// # }
    /// # #[cfg(not(feature = "ureq"))]
    /// # fn main() {}
    /// ```
    pub fn browse<E: Browsable>(&self) -> BrowseStart<'_, Self, E> {
        BrowseStart {
            client: self,
            entity: std::marker::PhantomData,
        }
    }

    /// Search with a typed or raw Lucene query:
    /// `client.search::<Artist>(ArtistQuery::new().artist("nirvana"))`.
    pub fn search<E: Searchable>(
        &self,
        query: impl Into<SearchQuery<E>>,
    ) -> SearchBuilder<'_, Self, E> {
        SearchBuilder {
            client: self,
            endpoint: Search::new(query),
        }
    }

    /// A handle on this client whose requests end at most `deadline` after
    /// they start, waits and retries included.
    ///
    /// The handle shares everything with this client (settings, limiter,
    /// transport): it is as cheap as a clone and registers nothing new.
    /// The deadline can only become shorter: the handle keeps the shortest
    /// of `deadline`, the client's
    /// [`deadline`](crate::ClientBuilder::deadline) and the one of a handle
    /// it was made from. When the next request slot comes after it, the
    /// request fails at once with
    /// [`RateLimitCause::NoSlotBeforeDeadline`](crate::RateLimitCause::NoSlotBeforeDeadline),
    /// without waiting. Each request of a pagination gets its own deadline.
    ///
    /// Use it to fit a request into the time left by an enclosing budget:
    /// `client.with_deadline(left).lookup(id).send()`, or
    /// `client.with_deadline(left).execute(&endpoint)`.
    #[must_use]
    pub fn with_deadline(&self, deadline: Duration) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            transport: Arc::clone(&self.transport),
            deadline: Some(self.deadline.map_or(deadline, |d| d.min(deadline))),
        }
    }

    /// Deadline of a request sent through this handle.
    fn call_deadline(&self) -> Duration {
        let client = self.shared.settings.deadline;
        self.deadline.map_or(client, |d| d.min(client))
    }

    /// Sends a submission: tag votes, ratings, barcodes or ISRCs (see the
    /// [`submit`](crate::submit) module). Needs a token.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] or [`Error::Config`] before sending (nothing
    /// to submit, an invalid tag or rating, no token); otherwise any
    /// [`Error`] of the request.
    #[cfg(feature = "submit")]
    pub fn submit<S: crate::submit::Submission + Sync>(&self, submission: &S) -> Result<(), Error> {
        self.execute(submission)
    }

    /// Adds entities to a collection of the user (`PUT`, scope
    /// `collection`), in requests of at most 400 entities. Unknown
    /// identifiers are ignored by MusicBrainz, and an entity already held
    /// is not an error.
    ///
    /// # Errors
    ///
    /// An [`Error`] before anything is sent (no token, no User-Agent).
    /// A request that fails afterwards is reported in
    /// [`BatchOutcome::failed`](crate::submit::BatchOutcome::failed), and
    /// the next requests are still sent.
    #[cfg(feature = "submit")]
    pub fn add_to_collection<E: crate::submit::Collectable>(
        &self,
        collection: Mbid<crate::model::Collection>,
        entities: &[Mbid<E>],
    ) -> Result<crate::submit::BatchOutcome, Error> {
        self.edit_collection(collection, entities, crate::transport::Method::Put)
    }

    /// Removes entities from a collection of the user (`DELETE`, scope
    /// `collection`), in requests of at most 400 entities.
    ///
    /// # Errors
    ///
    /// As [`add_to_collection`](Self::add_to_collection).
    #[cfg(feature = "submit")]
    pub fn remove_from_collection<E: crate::submit::Collectable>(
        &self,
        collection: Mbid<crate::model::Collection>,
        entities: &[Mbid<E>],
    ) -> Result<crate::submit::BatchOutcome, Error> {
        self.edit_collection(collection, entities, crate::transport::Method::Delete)
    }

    #[cfg(feature = "submit")]
    fn edit_collection<E: crate::submit::Collectable>(
        &self,
        collection: Mbid<crate::model::Collection>,
        entities: &[Mbid<E>],
        method: crate::transport::Method,
    ) -> Result<crate::submit::BatchOutcome, Error> {
        let plan = crate::submit::plan_collection_edit(
            &self.shared.settings,
            collection,
            entities,
            method,
        )?;
        let mut outcome = crate::submit::BatchOutcome::default();
        for (range, edit) in plan {
            outcome.record(range, self.execute(&edit));
        }
        Ok(outcome)
    }

    /// State of the rate limiter used by this client (`None` if disabled).
    #[must_use]
    pub fn throttle_stats(&self) -> Option<ThrottleStats> {
        self.shared.limiter.as_ref().map(|l| l.stats())
    }

    /// Holds back every request of this client's limiter until `until`.
    ///
    /// Use it to honour a server delay that outlives the process: store the
    /// end of a `Retry-After` received through
    /// [`on_rate_limited`](crate::ClientBuilder::on_rate_limited) or in
    /// [`Error::RateLimited`], then call this method after the restart. A
    /// shared limiter holds back every client of the host in the process.
    ///
    /// The deferral can only delay requests: a moment in the past changes
    /// nothing, and an earlier moment does not cancel a later one. It is not
    /// capped, so a stored value must be checked by the caller. Requests
    /// whose deadline comes before `until` fail at once with
    /// [`RateLimitCause::NoSlotBeforeDeadline`](crate::RateLimitCause::NoSlotBeforeDeadline),
    /// without waiting. The deferral is not shared with other processes,
    /// and it has no effect when the limiter is disabled.
    pub fn defer_until(&self, until: SystemTime) {
        if let Some(limiter) = &self.shared.limiter {
            limiter.defer_until(Instant::now(), SystemTime::now(), until);
        }
    }
}

impl<T: BlockingTransport, E: Entity> LookupBuilder<'_, BlockingClient<T>, E> {
    /// Executes the lookup.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; [`Error::NotFound`] if the MBID does not exist.
    pub fn send(self) -> Result<E, Error> {
        self.client.execute(&self.endpoint)
    }
}

impl<'c, T: BlockingTransport, E: Browsable> BrowseBuilder<'c, BlockingClient<T>, E> {
    /// Fetches one page (API default size, 25, unless `limit` is set).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn send(self) -> Result<Page<E>, Error> {
        self.client.execute(&self.endpoint)
    }

    /// All the pages, fetched one by one as the iterator advances (100 items
    /// per page unless `limit` is set). Stops after the first error.
    pub fn pages(self) -> Pages<'c, T, crate::query::Browse<E>> {
        Pages {
            client: self.client,
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the items, page after page. Stops after the first error.
    pub fn items(self) -> Items<'c, T, crate::query::Browse<E>> {
        Items {
            pages: self.pages(),
            buffer: std::collections::VecDeque::new(),
        }
    }
}

/// Iterator over the pages of a paginated request. See
/// [`BrowseBuilder::pages`].
#[derive(Debug)]
#[must_use = "iterators do nothing unless consumed"]
pub struct Pages<'c, T: BlockingTransport, P> {
    client: &'c BlockingClient<T>,
    paginator: Paginator<P>,
}

impl<T: BlockingTransport, P: PagedEndpoint> Iterator for Pages<'_, T, P> {
    type Item = Result<Page<P::Item>, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        let request = self.paginator.take()?;
        Some(self.client.execute(&request).inspect(|page| {
            self.paginator.advance(&request, page);
        }))
    }
}

/// Iterator over the items of a paginated request. See
/// [`BrowseBuilder::items`].
#[derive(Debug)]
#[must_use = "iterators do nothing unless consumed"]
pub struct Items<'c, T: BlockingTransport, P: PagedEndpoint> {
    pages: Pages<'c, T, P>,
    buffer: std::collections::VecDeque<P::Item>,
}

impl<T: BlockingTransport, P: PagedEndpoint> Iterator for Items<'_, T, P> {
    type Item = Result<P::Item, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.buffer.pop_front() {
                return Some(Ok(item));
            }
            match self.pages.next()? {
                Ok(page) => self.buffer.extend(page.items),
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

impl<'c, T: BlockingTransport, E: Searchable> SearchBuilder<'c, BlockingClient<T>, E> {
    /// Fetches one page of results (API default size, 25, unless `limit` is set).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn send(self) -> Result<SearchPage<E>, Error> {
        self.client.execute(&self.endpoint)
    }

    /// All the pages of results (100 per page unless `limit` is set).
    pub fn pages(self) -> Pages<'c, T, Search<E>> {
        Pages {
            client: self.client,
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the results, page after page.
    pub fn items(self) -> Items<'c, T, Search<E>> {
        Items {
            pages: self.pages(),
            buffer: std::collections::VecDeque::new(),
        }
    }
}

impl<T: BlockingTransport, K: LookupCode> ByCodeBuilder<'_, BlockingClient<T>, K> {
    /// Executes the lookup.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; an unknown code gives an empty list, not an error.
    pub fn send(self) -> Result<Vec<K::Item>, Error> {
        self.client.execute(&self.endpoint)
    }
}

impl<T: BlockingTransport> ByUrlsBuilder<'_, BlockingClient<T>> {
    /// Executes the lookup, one request per 100 URLs.
    ///
    /// # Errors
    ///
    /// Any [`Error`] of one of the requests; unknown URLs are not errors.
    pub fn send(self) -> Result<Vec<crate::model::Url>, Error> {
        let mut urls = Vec::new();
        for endpoint in self.endpoints() {
            urls.extend(self.client.execute(&endpoint)?);
        }
        Ok(urls)
    }
}

impl<T: BlockingTransport> DiscLookupBuilder<'_, BlockingClient<T>> {
    /// Executes the lookup.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; nothing found is [`DiscIdResult::NoMatch`], not an error.
    pub fn send(self) -> Result<DiscIdResult, Error> {
        self.client.execute(&self.endpoint)
    }
}

impl<'c, T: BlockingTransport> GenresBuilder<'c, BlockingClient<T>> {
    /// Fetches one page (API default size, 25, unless `limit` is set).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn send(self) -> Result<Page<crate::model::Genre>, Error> {
        self.client.execute(&self.endpoint)
    }

    /// All the pages (100 genres per page unless `limit` is set). Stops
    /// after the first error.
    pub fn pages(self) -> Pages<'c, T, crate::query::AllGenres> {
        Pages {
            client: self.client,
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the genres, page after page. Stops after the first error.
    pub fn items(self) -> Items<'c, T, crate::query::AllGenres> {
        Items {
            pages: self.pages(),
            buffer: std::collections::VecDeque::new(),
        }
    }
}

impl<T: BlockingTransport> GenreNamesBuilder<'_, BlockingClient<T>> {
    /// Executes the request.
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn send(self) -> Result<Vec<String>, Error> {
        self.client.execute(&crate::query::GenreNames)
    }
}
