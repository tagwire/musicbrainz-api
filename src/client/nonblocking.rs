//! Async client and driver.

use std::sync::Arc;
use std::time::Instant;

use super::builder::{Async, ClientBuilder, HasUserAgent};
use crate::config::{ConfigError, ThrottleStats};
use crate::endpoint::{Endpoint, build_request};
use crate::error::Error;
use crate::ids::Mbid;
use crate::pipeline::{Call, Clock, Event, Shared, Step};
use crate::query::{Browsable, BrowseBuilder, BrowseStart, Entity, Lookup, LookupBuilder, Page};
use crate::transport::AsyncTransport;

macro_rules! client_doc {
    ($item:item) => {
        /// Async client. Cheap to clone; clones share their configuration.
        ///
        /// The rate limiter belongs to the process (ADR-014): every client
        /// of the same host, blocking or async, shares it. Dropping a
        /// request future gives up its slot (under-use, never excess).
        ///
        /// ```no_run
        /// # #[cfg(feature = "reqwest")]
        /// # async fn demo() -> Result<(), musicbrainz_api::Error> {
        /// use musicbrainz_api::prelude::*;
        ///
        /// let client = Client::builder()
        ///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        ///     .build()?;
        /// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
        /// let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send().await?;
        /// # Ok(())
        /// # }
        /// ```
        $item
    };
}

#[cfg(feature = "reqwest")]
client_doc! {
    pub struct Client<T: AsyncTransport = crate::transport::ReqwestTransport> {
        shared: Arc<Shared>,
        transport: Arc<T>,
    }
}

#[cfg(not(feature = "reqwest"))]
client_doc! {
    pub struct Client<T: AsyncTransport> {
        shared: Arc<Shared>,
        transport: Arc<T>,
    }
}

#[cfg(feature = "reqwest")]
impl Client {
    /// Builder of a client using [`ReqwestTransport`](crate::transport::ReqwestTransport)
    /// (or another transport via `.transport(…)`).
    pub fn builder() -> ClientBuilder<Async> {
        ClientBuilder::new_async()
    }
}

#[cfg(feature = "reqwest")]
impl ClientBuilder<Async, super::builder::DefaultTransport, HasUserAgent> {
    /// Builds the client with the default `reqwest` transport.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] if the settings are inconsistent or TLS cannot be
    /// initialised.
    pub fn build(self) -> Result<Client, ConfigError> {
        let transport =
            crate::transport::ReqwestTransport::new().map_err(|e| ConfigError::InvalidSetting {
                reason: format!("cannot initialise the HTTP client: {e}"),
            })?;
        self.transport(transport).build()
    }
}

impl<T: AsyncTransport> ClientBuilder<Async, T, HasUserAgent> {
    /// Builds the client.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] if the settings are inconsistent.
    pub fn build(self) -> Result<Client<T>, ConfigError> {
        self.settings.validate()?;
        Ok(Client {
            shared: Arc::new(Shared::new(self.settings)),
            transport: Arc::new(self.transport),
        })
    }
}

impl<T: AsyncTransport> Clone for Client<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            transport: Arc::clone(&self.transport),
        }
    }
}

impl<T: AsyncTransport> std::fmt::Debug for Client<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("settings", &self.shared.settings)
            .finish_non_exhaustive()
    }
}

impl<T: AsyncTransport> Client<T> {
    /// Executes any endpoint through the processing chain (limiter,
    /// retries, redirects, parsing).
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub async fn execute<E: Endpoint + Sync + ?Sized>(&self, ep: &E) -> Result<E::Output, Error> {
        let request = build_request(&self.shared.settings, ep)?;
        let max_body = self.shared.settings.max_body;
        let mut call = Call::new(Arc::clone(&self.shared), request, Instant::now());
        let mut event = Event::Ready;
        loop {
            match call.advance(event, Clock::now()) {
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

impl<T: AsyncTransport, E: Entity> LookupBuilder<'_, Client<T>, E> {
    /// Executes the lookup.
    ///
    /// # Errors
    ///
    /// Any [`Error`]; [`Error::NotFound`] if the MBID does not exist.
    pub async fn send(self) -> Result<E, Error> {
        self.client.execute(&self.endpoint).await
    }
}

impl<T: AsyncTransport, E: Browsable> BrowseBuilder<'_, Client<T>, E> {
    /// Fetches one page.
    ///
    /// # Errors
    ///
    /// Any [`Error`].
    pub async fn send(self) -> Result<Page<E>, Error> {
        self.client.execute(&self.endpoint).await
    }
}
