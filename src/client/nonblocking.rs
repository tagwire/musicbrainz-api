//! Async client and driver.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use futures_core::Stream;

use super::builder::Async;
use super::common::{client_impls, client_methods, send_methods, submit_methods};
use crate::endpoint::{Endpoint, auth_of, build_request};
use crate::error::Error;
use crate::pipeline::{Call, Clock, Event, Shared, Step};
use crate::query::{
    Browsable, BrowseBuilder, GenresBuilder, Page, PagedEndpoint, Paginator, Search, SearchBuilder,
    Searchable,
};
use crate::transport::AsyncTransport;

/// Async client. Cheap to clone; clones share their configuration.
///
/// The rate limiter belongs to the process: every client of the
/// same host, blocking or async, shares it. A request future dropped while
/// it waits for its slot (cancellation, timeout) gives the slot back when
/// no later request holds one; the rate is never exceeded.
///
/// Built with `musicbrainz_api_reqwest::builder()` (crate
/// `musicbrainz-api-reqwest`, tokio), or with [`ClientBuilder::new_async`](crate::ClientBuilder::new_async)
/// and any [`AsyncTransport`].
///
/// ```no_run
/// # async fn demo() -> Result<(), musicbrainz_api::Error> {
/// use musicbrainz_api::prelude::*;
///
/// let client = musicbrainz_api_reqwest::builder()?
///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
///     .build()?;
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send().await?;
/// # Ok(())
/// # }
/// ```
pub struct Client<T: AsyncTransport> {
    shared: Arc<Shared>,
    transport: Arc<T>,
    /// Shorter deadline of this handle (`with_deadline`), if any.
    deadline: Option<Duration>,
}

client_impls!(Client, AsyncTransport, Async);

impl<T: AsyncTransport> Client<T> {
    /// Executes any endpoint through the processing chain (limiter,
    /// retries, redirects, parsing).
    ///
    /// The response is decoded on the task that awaits this future, in one
    /// pass over the body: a few milliseconds for a page of 100 results.
    /// With a very large `max_body` and large responses, decode from a
    /// task that may block (`tokio::task::spawn_blocking` around a
    /// `BlockingClient`, for instance).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub async fn execute<E: Endpoint + Sync + ?Sized>(&self, ep: &E) -> Result<E::Output, Error> {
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
                    self.transport.sleep(d).await;
                    event = Event::Ready;
                }
                Step::Send(req, timeouts) => {
                    event = match self.transport.send(req, &timeouts, max_body).await {
                        Ok(resp) => Event::Response(resp),
                        Err(e) => Event::TransportError(e),
                    };
                }
                Step::Done(result) => return ep.parse(result?),
            }
        }
    }

    /// The clock the pipeline runs on: the transport's, so that its
    /// sleeps and the core agree.
    fn now(&self) -> std::time::Instant {
        self.transport.now()
    }

    client_methods! {
        ///
        /// ```no_run
        /// # async fn demo() -> Result<(), musicbrainz_api::Error> {
        /// use musicbrainz_api::model::Release;
        /// use musicbrainz_api::prelude::*;
        ///
        /// # let client = musicbrainz_api_reqwest::builder()?
        /// #     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        /// #     .build()?;
        /// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
        /// // One page.
        /// let page = client.browse::<Release>().by(nirvana).limit(Limit::MAX).send().await?;
        /// println!("{} of {} releases", page.items.len(), page.count);
        /// // Every release: a `Stream` fetching the next pages on demand.
        /// let releases = client.browse::<Release>().by(nirvana).items();
        /// # drop(releases);
        /// # Ok(())
        /// # }
        /// ```
    }

    submit_methods! {
        async: [async],
        await: [.await],
        submission: [+ Sync],
    }
}

send_methods! {
    client: Client,
    transport: AsyncTransport,
    async: [async],
    await: [.await],
    code_item_bound: [Send],
}

impl<T: AsyncTransport, E: Browsable> BrowseBuilder<'_, Client<T>, E> {
    /// All the pages as a [`Stream`](futures_core::Stream), fetched one by
    /// one as it is polled (100 items per page unless `limit` is set). Ends
    /// after the first error.
    pub fn pages(self) -> PageStream<T, crate::query::Browse<E>>
    where
        E: Send,
    {
        PageStream {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
            in_flight: None,
        }
    }

    /// All the items as a [`Stream`](futures_core::Stream), page after page.
    /// Ends after the first error.
    pub fn items(self) -> ItemStream<T, crate::query::Browse<E>>
    where
        E: Send,
    {
        ItemStream {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}

type PageFuture<P> =
    Pin<Box<dyn Future<Output = (P, Result<Page<<P as PagedEndpoint>::Item>, Error>)> + Send>>;

/// Stream of the pages of a paginated request. See [`BrowseBuilder::pages`].
/// Dropping it cancels the request in flight: a request still waiting for its
/// rate-limiter slot gives the slot back, one already sent keeps it.
#[must_use = "streams do nothing unless polled"]
pub struct PageStream<T: AsyncTransport, P: PagedEndpoint> {
    client: Client<T>,
    paginator: Paginator<P>,
    in_flight: Option<PageFuture<P>>,
}

impl<T: AsyncTransport, P: PagedEndpoint> std::fmt::Debug for PageStream<T, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PageStream")
            .field("in_flight", &self.in_flight.is_some())
            .finish_non_exhaustive()
    }
}

impl<T, P> Stream for PageStream<T, P>
where
    T: AsyncTransport + 'static,
    P: PagedEndpoint + Send + Sync + Unpin + 'static,
    P::Item: Send,
{
    type Item = Result<Page<P::Item>, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        if this.in_flight.is_none() {
            let Some(request) = this.paginator.take() else {
                return Poll::Ready(None);
            };
            let client = this.client.clone();
            this.in_flight = Some(Box::pin(async move {
                let result = client.execute(&request).await;
                (request, result)
            }));
        }
        let Some(fut) = this.in_flight.as_mut() else {
            return Poll::Ready(None);
        };
        match fut.as_mut().poll(cx) {
            Poll::Pending => Poll::Pending,
            Poll::Ready((request, result)) => {
                this.in_flight = None;
                if let Ok(page) = &result {
                    this.paginator.advance(&request, page);
                }
                Poll::Ready(Some(result))
            }
        }
    }
}

/// Stream of the items of a paginated request. See [`BrowseBuilder::items`].
#[must_use = "streams do nothing unless polled"]
pub struct ItemStream<T: AsyncTransport, P: PagedEndpoint> {
    pages: PageStream<T, P>,
    buffer: std::vec::IntoIter<P::Item>,
}

impl<T: AsyncTransport, P: PagedEndpoint> std::fmt::Debug for ItemStream<T, P> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ItemStream")
            .field("buffered", &self.buffer.len())
            .finish_non_exhaustive()
    }
}

impl<T, P> Stream for ItemStream<T, P>
where
    T: AsyncTransport + 'static,
    P: PagedEndpoint + Send + Sync + Unpin + 'static,
    P::Item: Send + Unpin,
{
    type Item = Result<P::Item, Error>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let this = &mut *self;
        loop {
            if let Some(item) = this.buffer.next() {
                return Poll::Ready(Some(Ok(item)));
            }
            match Pin::new(&mut this.pages).poll_next(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(None) => return Poll::Ready(None),
                Poll::Ready(Some(Err(e))) => return Poll::Ready(Some(Err(e))),
                Poll::Ready(Some(Ok(page))) => this.buffer = page.items.into_iter(),
            }
        }
    }
}

impl<T: AsyncTransport, E: Searchable> SearchBuilder<'_, Client<T>, E> {
    /// All the pages of results as a stream (100 per page unless `limit` is set).
    pub fn pages(self) -> PageStream<T, Search<E>>
    where
        E: Send,
    {
        PageStream {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
            in_flight: None,
        }
    }

    /// All the results as a stream, page after page.
    pub fn items(self) -> ItemStream<T, Search<E>>
    where
        E: Send,
    {
        ItemStream {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}

impl<T: AsyncTransport> GenresBuilder<'_, Client<T>> {
    /// All the pages as a [`Stream`](futures_core::Stream) (100 genres per
    /// page unless `limit` is set). Ends after the first error.
    pub fn pages(self) -> PageStream<T, crate::query::AllGenres> {
        PageStream {
            client: self.client.clone(),
            paginator: Paginator::new(self.endpoint.for_iteration()),
            in_flight: None,
        }
    }

    /// All the genres as a stream, page after page. Ends after the first
    /// error.
    pub fn items(self) -> ItemStream<T, crate::query::AllGenres> {
        ItemStream {
            pages: self.pages(),
            buffer: Vec::new().into_iter(),
        }
    }
}
