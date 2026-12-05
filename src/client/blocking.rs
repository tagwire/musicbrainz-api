//! Blocking client and driver.

use std::sync::Arc;
use std::time::{Duration, Instant};

use super::builder::Blocking;
use super::common::{client_impls, client_methods, send_methods, submit_methods};
use crate::endpoint::{Endpoint, auth_of, build_request};
use crate::error::Error;
use crate::pipeline::{Call, Clock, Event, Shared, Step};
use crate::query::{
    Browsable, BrowseBuilder, GenresBuilder, Page, PagedEndpoint, Paginator, Search, SearchBuilder,
    Searchable,
};
use crate::transport::BlockingTransport;

/// Blocking client. Cheap to clone; clones share their configuration.
///
/// The rate limiter belongs to the process: every client of the
/// same host, blocking or async, shares it.
///
/// Built with `musicbrainz_api_ureq::builder()` (crate
/// `musicbrainz-api-ureq`), or with
/// [`ClientBuilder::blocking`](crate::ClientBuilder::blocking) and any
/// [`BlockingTransport`].
///
/// ```no_run
/// # fn main() -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::prelude::*;
///
/// let client = musicbrainz_api_ureq::builder()
///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
///     .build()?;
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send()?;
/// # Ok(())
/// # }
/// ```
pub struct BlockingClient<T: BlockingTransport> {
    shared: Arc<Shared>,
    transport: Arc<T>,
    /// Shorter deadline of this handle (`with_deadline`), if any.
    deadline: Option<Duration>,
}

client_impls!(BlockingClient, BlockingTransport, Blocking);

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
            self.now(),
            limit,
        );
        let mut event = Event::Ready;
        loop {
            match call.advance(event, Clock::at(self.now())) {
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

    /// The clock the pipeline runs on: the thread sleeps on the system
    /// clock, which the core reads too.
    #[expect(
        clippy::unused_self,
        reason = "the async client reads its transport's clock, and the shared code calls both alike"
    )]
    fn now(&self) -> Instant {
        Instant::now()
    }

    client_methods! {
        ///
        /// ```no_run
        /// # fn main() -> Result<(), musicbrainz_api::Error> {
        /// use musicbrainz_api::model::Release;
        /// use musicbrainz_api::prelude::*;
        ///
        /// # let client = musicbrainz_api_ureq::builder()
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
        /// ```
    }

    submit_methods! {
        async: [],
        await: [],
        submission: [],
    }
}

send_methods! {
    client: BlockingClient,
    transport: BlockingTransport,
    async: [],
    await: [],
    code_item_bound: [],
}

impl<T: BlockingTransport, E: Browsable> BrowseBuilder<'_, BlockingClient<T>, E> {
    /// All the pages, fetched one by one as the iterator advances (100 items
    /// per page unless `limit` is set). Stops after the first error.
    pub fn pages(self) -> Pages<T, crate::query::Browse<E>> {
        Pages {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the items, page after page. Stops after the first error.
    pub fn items(self) -> Items<T, crate::query::Browse<E>> {
        Items {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}

/// Iterator over the pages of a paginated request. See
/// [`BrowseBuilder::pages`].
#[derive(Debug)]
#[must_use = "iterators do nothing unless consumed"]
pub struct Pages<T: BlockingTransport, P> {
    client: BlockingClient<T>,
    paginator: Paginator<P>,
}

impl<T: BlockingTransport, P: PagedEndpoint> Iterator for Pages<T, P> {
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
pub struct Items<T: BlockingTransport, P: PagedEndpoint> {
    pages: Pages<T, P>,
    buffer: std::vec::IntoIter<P::Item>,
}

impl<T: BlockingTransport, P: PagedEndpoint> Iterator for Items<T, P> {
    type Item = Result<P::Item, Error>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some(item) = self.buffer.next() {
                return Some(Ok(item));
            }
            match self.pages.next()? {
                Ok(page) => self.buffer = page.items.into_iter(),
                Err(e) => return Some(Err(e)),
            }
        }
    }
}

impl<T: BlockingTransport, E: Searchable> SearchBuilder<'_, BlockingClient<T>, E> {
    /// All the pages of results (100 per page unless `limit` is set).
    pub fn pages(self) -> Pages<T, Search<E>> {
        Pages {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the results, page after page.
    pub fn items(self) -> Items<T, Search<E>> {
        Items {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}

impl<T: BlockingTransport> GenresBuilder<'_, BlockingClient<T>> {
    /// All the pages (100 genres per page unless `limit` is set). Stops
    /// after the first error.
    pub fn pages(self) -> Pages<T, crate::query::AllGenres> {
        Pages {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
        }
    }

    /// All the genres, page after page. Stops after the first error.
    pub fn items(self) -> Items<T, crate::query::AllGenres> {
        Items {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}
