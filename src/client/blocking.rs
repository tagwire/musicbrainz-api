//! Blocking client and driver.

use std::sync::Arc;
use std::time::Instant;

use super::builder::{Blocking, ClientBuilder, HasUserAgent};
use crate::config::{ConfigError, ThrottleStats};
use crate::endpoint::{Endpoint, build_request};
use crate::error::Error;
use crate::ids::Mbid;
use crate::pipeline::{Call, Clock, Event, Shared, Step};
use crate::query::{Browsable, BrowseBuilder, BrowseStart, Entity, Lookup, LookupBuilder, Page};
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
    }
}

#[cfg(not(feature = "ureq"))]
blocking_client_doc! {
    pub struct BlockingClient<T: BlockingTransport> {
        shared: Arc<Shared>,
        transport: Arc<T>,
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
        })
    }
}

impl<T: BlockingTransport> Clone for BlockingClient<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            transport: Arc::clone(&self.transport),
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
        let mut call = Call::new(Arc::clone(&self.shared), request, Instant::now());
        let mut event = Event::Ready;
        loop {
            match call.advance(event, Clock::now()) {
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

    /// Browse: `client.browse::<Artist>().by(area_id)`. Exactly one `by`
    /// is required; the URL parameter follows from the identifier's type.
    pub fn browse<E: Browsable>(&self) -> BrowseStart<'_, Self, E> {
        BrowseStart {
            client: self,
            entity: std::marker::PhantomData,
        }
    }

    /// State of the rate limiter used by this client (`None` if disabled).
    #[must_use]
    pub fn throttle_stats(&self) -> Option<ThrottleStats> {
        self.shared.limiter.as_ref().map(|l| l.stats())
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

impl<T: BlockingTransport, E: Browsable> BrowseBuilder<'_, BlockingClient<T>, E> {
    /// Fetches one page.
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub fn send(self) -> Result<Page<E>, Error> {
        self.client.execute(&self.endpoint)
    }
}
