//! Code shared by the blocking and the async clients.
//!
//! Both clients have the same methods with the same documentation; only
//! the sending differs (`fn` or `async fn`, `.await`). These macros write
//! that code once. Each client module invokes them with its own type, its
//! transport trait and, where it matters, the `async` and `.await` tokens
//! and the extra bounds an async future needs.
//!
//! Every client type has the fields `shared: Arc<Shared>`,
//! `transport: Arc<T>` and `deadline: Option<Duration>`, and a private
//! `fn now(&self) -> Instant` reading the clock the pipeline runs on.

/// `build()`, `Clone` and `Debug` of a client type.
macro_rules! client_impls {
    ($client:ident, $transport:path, $kind:ty) => {
        impl<T: $transport> $crate::client::ClientBuilder<$kind, T, $crate::client::HasUserAgent> {
            /// Builds the client.
            ///
            /// # Errors
            ///
            /// [`ConfigError`](crate::config::ConfigError) if the settings
            /// are inconsistent.
            pub fn build(mut self) -> Result<$client<T>, $crate::config::ConfigError> {
                self.settings.validate()?;
                self.transport.configure(&self.settings.timeouts);
                Ok($client {
                    shared: ::std::sync::Arc::new($crate::pipeline::Shared::new(self.settings)),
                    transport: ::std::sync::Arc::new(self.transport),
                    deadline: None,
                })
            }
        }

        impl<T: $transport> Clone for $client<T> {
            fn clone(&self) -> Self {
                Self {
                    shared: ::std::sync::Arc::clone(&self.shared),
                    transport: ::std::sync::Arc::clone(&self.transport),
                    deadline: self.deadline,
                }
            }
        }

        impl<T: $transport> ::std::fmt::Debug for $client<T> {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.debug_struct(stringify!($client))
                    .field("settings", &self.shared.settings)
                    .finish_non_exhaustive()
            }
        }
    };
}

/// The methods of a client that send nothing: request builders, deadline
/// handle, limiter state. Invoked inside the client's `impl` block; the
/// attributes given before `browse` document it (its example differs).
macro_rules! client_methods {
    ($(#[$browse_doc:meta])*) => {
        /// Lookup by MBID.
        pub fn lookup<E: $crate::query::Entity>(
            &self,
            id: $crate::ids::Mbid<E>,
        ) -> $crate::query::LookupBuilder<'_, Self, E> {
            $crate::query::LookupBuilder {
                client: self,
                endpoint: $crate::query::Lookup::new(id),
            }
        }

        /// Recordings holding an ISRC (empty if none). No pagination.
        pub fn by_isrc(
            &self,
            isrc: $crate::ids::Isrc,
        ) -> $crate::query::ByCodeBuilder<'_, Self, $crate::ids::Isrc> {
            $crate::query::ByCodeBuilder {
                client: self,
                endpoint: $crate::query::ByCode::new(isrc),
            }
        }

        /// Works holding an ISWC (empty if none). No pagination.
        pub fn by_iswc(
            &self,
            iswc: $crate::ids::Iswc,
        ) -> $crate::query::ByCodeBuilder<'_, Self, $crate::ids::Iswc> {
            $crate::query::ByCodeBuilder {
                client: self,
                endpoint: $crate::query::ByCode::new(iswc),
            }
        }

        /// URLs known to MusicBrainz among these (unknown ones are left out),
        /// in requests of 100 URLs.
        pub fn by_urls(
            &self,
            urls: impl IntoIterator<Item = impl AsRef<str>>,
        ) -> $crate::query::ByUrlsBuilder<'_, Self> {
            $crate::query::ByUrlsBuilder {
                client: self,
                resources: urls.into_iter().map(|u| u.as_ref().to_owned()).collect(),
                inc: Vec::new(),
            }
        }

        /// What MusicBrainz knows of a disc ID: the disc and its releases, a
        /// CD stub, or (with `.toc(…)`) the releases with a matching layout.
        pub fn by_disc_id(
            &self,
            id: $crate::ids::DiscId,
        ) -> $crate::query::DiscLookupBuilder<'_, Self> {
            $crate::query::DiscLookupBuilder {
                client: self,
                endpoint: $crate::query::DiscLookup::by_disc_id(id),
            }
        }

        /// Releases whose track layout matches a table of contents (fuzzy).
        pub fn by_toc(&self, toc: $crate::ids::Toc) -> $crate::query::DiscLookupBuilder<'_, Self> {
            $crate::query::DiscLookupBuilder {
                client: self,
                endpoint: $crate::query::DiscLookup::by_toc(toc),
            }
        }

        /// The description of a collection (name, owner, kind, size). Its
        /// content is browsed: `client.browse::<Release>().by(id)`.
        pub fn collection(
            &self,
            id: $crate::ids::Mbid<$crate::model::Collection>,
        ) -> $crate::query::LookupBuilder<'_, Self, $crate::model::Collection> {
            self.lookup(id)
        }

        /// The public collections of an editor, page by page;
        /// `.include_private()` adds the private ones (authentication required).
        pub fn collections_of(
            &self,
            editor: &$crate::ids::EditorName,
        ) -> $crate::query::BrowseBuilder<'_, Self, $crate::model::Collection> {
            self.browse::<$crate::model::Collection>().by_editor(editor)
        }

        /// Every genre, sorted by name: one page with `send()`, or all of them
        /// with `pages()` / `items()`.
        pub fn genres(&self) -> $crate::query::GenresBuilder<'_, Self> {
            $crate::query::GenresBuilder {
                client: self,
                endpoint: $crate::query::AllGenres::new(),
            }
        }

        /// The names of every genre, in a single text request.
        pub const fn genre_names(&self) -> $crate::query::GenreNamesBuilder<'_, Self> {
            $crate::query::GenreNamesBuilder { client: self }
        }

        /// Browse: `client.browse::<Artist>().by(area_id)`. Exactly one `by`
        /// is required; the URL parameter follows from the identifier's type.
        $(#[$browse_doc])*
        pub fn browse<E: $crate::query::Browsable>(&self) -> $crate::query::BrowseStart<'_, Self, E> {
            $crate::query::BrowseStart {
                client: self,
                entity: ::std::marker::PhantomData,
            }
        }

        /// Search with a typed or raw Lucene query:
        /// `client.search::<Artist>(ArtistQuery::new().artist("nirvana"))`.
        pub fn search<E: $crate::query::Searchable>(
            &self,
            query: impl Into<$crate::query::SearchQuery<E>>,
        ) -> $crate::query::SearchBuilder<'_, Self, E> {
            $crate::query::SearchBuilder {
                client: self,
                endpoint: $crate::query::Search::new(query),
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
        pub fn with_deadline(&self, deadline: ::std::time::Duration) -> Self {
            Self {
                shared: ::std::sync::Arc::clone(&self.shared),
                transport: ::std::sync::Arc::clone(&self.transport),
                deadline: Some(self.deadline.map_or(deadline, |d| d.min(deadline))),
            }
        }

        /// Deadline of a request sent through this handle.
        fn call_deadline(&self) -> ::std::time::Duration {
            let client = self.shared.settings.deadline;
            self.deadline.map_or(client, |d| d.min(client))
        }

        /// State of the rate limiter used by this client (`None` if disabled).
        #[must_use]
        pub fn throttle_stats(&self) -> Option<$crate::config::ThrottleStats> {
            self.shared.limiter.as_ref().map(|l| l.stats())
        }

        /// Holds back every request of this client's limiter until `until`.
        ///
        /// Use it to honour a server delay that outlives the process: store the
        /// end of a `Retry-After` received through
        /// [`on_rate_limited`](crate::ClientBuilder::on_rate_limited) or in
        /// [`Error::RateLimited`](crate::Error::RateLimited), then call this
        /// method after the restart. A shared limiter holds back every client
        /// of the host in the process.
        ///
        /// The deferral can only delay requests: a moment in the past changes
        /// nothing, and an earlier moment does not cancel a later one. A
        /// moment more than one hour ahead is brought back to one hour (with
        /// a `tracing` warning): MusicBrainz asks for seconds, so a longer
        /// stored delay is more likely a corrupt value or a clock error. Requests
        /// whose deadline comes before `until` fail at once with
        /// [`RateLimitCause::NoSlotBeforeDeadline`](crate::RateLimitCause::NoSlotBeforeDeadline),
        /// without waiting. The deferral is not shared with other processes,
        /// and it has no effect when the limiter is disabled.
        pub fn defer_until(&self, until: ::std::time::SystemTime) {
            if let Some(limiter) = &self.shared.limiter {
                limiter.defer_until(self.now(), ::std::time::SystemTime::now(), until);
            }
        }
    };
}

/// The submission methods of a client (feature `submit`). Invoked inside
/// the client's `impl` block with the `async` and `.await` tokens (empty
/// for the blocking client) and the extra bounds of a submission.
macro_rules! submit_methods {
    (
        async: [$($async:tt)?],
        await: [$($await:tt)*],
        submission: [$($submission_bound:tt)*] $(,)?
    ) => {
        /// Sends a submission: tag votes, ratings, barcodes or ISRCs (see the
        /// [`submit`](crate::submit) module). Needs a token.
        ///
        /// # Errors
        ///
        /// [`Error::InvalidInput`](crate::Error::InvalidInput) or
        /// [`Error::Config`](crate::Error::Config) before sending (nothing
        /// to submit, an invalid tag or rating, no token); otherwise any
        /// [`Error`](crate::Error) of the request.
        #[cfg(feature = "submit")]
        pub $($async)? fn submit<S: $crate::submit::Submission $($submission_bound)*>(
            &self,
            submission: &S,
        ) -> Result<(), $crate::Error> {
            self.execute(submission) $($await)*
        }

        /// Adds entities to a collection of the user (`PUT`, scope
        /// `collection`), in requests of at most 400 entities. Unknown
        /// identifiers are ignored by MusicBrainz, and an entity already held
        /// is not an error.
        ///
        /// # Errors
        ///
        /// An [`Error`](crate::Error) before anything is sent (no token, no
        /// User-Agent). A request that fails afterwards is reported in
        /// [`BatchOutcome::failed`](crate::submit::BatchOutcome::failed), and
        /// the next requests are still sent.
        #[cfg(feature = "submit")]
        pub $($async)? fn add_to_collection<E: $crate::submit::Collectable>(
            &self,
            collection: $crate::ids::Mbid<$crate::model::Collection>,
            entities: &[$crate::ids::Mbid<E>],
        ) -> Result<$crate::submit::BatchOutcome, $crate::Error> {
            self.edit_collection(collection, entities, $crate::transport::Method::Put)
                $($await)*
        }

        /// Removes entities from a collection of the user (`DELETE`, scope
        /// `collection`), in requests of at most 400 entities.
        ///
        /// # Errors
        ///
        /// As [`add_to_collection`](Self::add_to_collection).
        #[cfg(feature = "submit")]
        pub $($async)? fn remove_from_collection<E: $crate::submit::Collectable>(
            &self,
            collection: $crate::ids::Mbid<$crate::model::Collection>,
            entities: &[$crate::ids::Mbid<E>],
        ) -> Result<$crate::submit::BatchOutcome, $crate::Error> {
            self.edit_collection(collection, entities, $crate::transport::Method::Delete)
                $($await)*
        }

        #[cfg(feature = "submit")]
        $($async)? fn edit_collection<E: $crate::submit::Collectable>(
            &self,
            collection: $crate::ids::Mbid<$crate::model::Collection>,
            entities: &[$crate::ids::Mbid<E>],
            method: $crate::transport::Method,
        ) -> Result<$crate::submit::BatchOutcome, $crate::Error> {
            let plan = $crate::submit::plan_collection_edit(
                &self.shared.settings,
                collection,
                entities,
                method,
            )?;
            let mut outcome = $crate::submit::BatchOutcome::default();
            for (range, edit) in plan {
                outcome.record(range, self.execute(&edit) $($await)*);
            }
            Ok(outcome)
        }
    };
}

/// `send()` of every request builder, for one client type. Pagination
/// (`pages()`, `items()`) differs between the clients and stays in each
/// client module.
macro_rules! send_methods {
    (
        client: $client:ident,
        transport: $transport:path,
        async: [$($async:tt)?],
        await: [$($await:tt)*],
        code_item_bound: [$($code_item_bound:path)?] $(,)?
    ) => {
        impl<T: $transport, E: $crate::query::Entity> $crate::query::LookupBuilder<'_, $client<T>, E> {
            /// Executes the lookup.
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error); a `404`
            /// ([`Error::is_not_found`](crate::Error::is_not_found)) if the
            /// MBID does not exist.
            pub $($async)? fn send(self) -> Result<E, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport, E: $crate::query::Browsable> $crate::query::BrowseBuilder<'_, $client<T>, E> {
            /// Fetches one page (API default size, 25, unless `limit` is set).
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error).
            pub $($async)? fn send(self) -> Result<$crate::query::Page<E>, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport, E: $crate::query::Searchable> $crate::query::SearchBuilder<'_, $client<T>, E> {
            /// Fetches one page of results (API default size, 25, unless `limit` is set).
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error).
            pub $($async)? fn send(self) -> Result<$crate::query::SearchPage<E>, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport, K: $crate::query::LookupCode> $crate::query::ByCodeBuilder<'_, $client<T>, K>
        $(where
            K::Item: $code_item_bound,)?
        {
            /// Executes the lookup.
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error); an unknown code gives an empty
            /// list, not an error.
            pub $($async)? fn send(self) -> Result<Vec<K::Item>, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport> $crate::query::ByUrlsBuilder<'_, $client<T>> {
            /// Executes the lookup, one request per 100 URLs. All or
            /// nothing: the first failed request ends the lookup, and the
            /// URLs found by the requests before it are dropped. To keep
            /// them, use [`send_partial`](Self::send_partial).
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error) of one of the requests; unknown
            /// URLs are not errors.
            pub $($async)? fn send(self) -> Result<Vec<$crate::model::Url>, $crate::Error> {
                let mut urls = Vec::new();
                for endpoint in self.endpoints() {
                    urls.extend(self.client.execute(&endpoint) $($await)* ?);
                }
                Ok(urls)
            }

            /// Executes the lookup, one request per 100 URLs, and goes on
            /// after a failed request: the outcome holds the URLs found and,
            /// for each failed request, the positions of its URLs in the
            /// list given and the error, so that only those are asked again.
            pub $($async)? fn send_partial(self) -> $crate::query::UrlsOutcome {
                let mut outcome = $crate::query::UrlsOutcome::default();
                let mut start = 0_usize;
                for endpoint in self.endpoints() {
                    let end = start.saturating_add(endpoint.len());
                    outcome.record(start..end, self.client.execute(&endpoint) $($await)*);
                    start = end;
                }
                outcome
            }
        }

        impl<T: $transport> $crate::query::DiscLookupBuilder<'_, $client<T>> {
            /// Executes the lookup.
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error); nothing found is
            /// [`DiscIdResult::NoMatch`](crate::query::DiscIdResult::NoMatch),
            /// not an error.
            pub $($async)? fn send(self) -> Result<$crate::query::DiscIdResult, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport> $crate::query::GenresBuilder<'_, $client<T>> {
            /// Fetches one page (API default size, 25, unless `limit` is set).
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error).
            pub $($async)? fn send(self) -> Result<$crate::query::Page<$crate::model::Genre>, $crate::Error> {
                self.client.execute(&self.endpoint) $($await)*
            }
        }

        impl<T: $transport> $crate::query::GenreNamesBuilder<'_, $client<T>> {
            /// Executes the request.
            ///
            /// # Errors
            ///
            /// Any [`Error`](crate::Error).
            pub $($async)? fn send(self) -> Result<Vec<String>, $crate::Error> {
                self.client.execute(&$crate::query::GenreNames) $($await)*
            }
        }
    };
}

pub(super) use {client_impls, client_methods, send_methods, submit_methods};
