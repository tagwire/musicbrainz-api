# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.5.10] - 2026-12-26

With `musicbrainz-api-ureq` 0.2.3; `musicbrainz-api-reqwest` is unchanged
(0.2.3). The code of the three crates is the same as before.

### Changed

- `musicbrainz-api-ureq`: the documentation says that TLS uses *aws-lc-rs*
  instead of *ring* from `ureq` 3.6 on. A project gets it when its own
  `ureq` is updated; building it needs a C compiler and `cmake`.

## [0.5.9] - 2026-12-26

### Fixed

- Global refusals pause the host for 3, 5, 9, 15, 31 and then 61 seconds,
  instead of 2, 4, 8, 15, 30 and 60. MusicBrainz seems to count everyone's
  requests in windows of two seconds, and to refuse the rest of them once a
  window is full, so most retries came back at the same point of a later
  window and were refused again.

The transport crates are unchanged.

## [0.5.8] - 2026-12-26

### Changed

- With `tracing`, a refusal that leaves the interval unchanged now emits
  `throttle.paused`, with the length of the pause, instead of
  `throttle.slowdown`. This covers a busy server, a suspended search or
  User-Agent, and an interval already at its maximum. While saturated,
  `throttle.saturated` is the only warning. Log filters that match
  `throttle.slowdown` to detect every refusal need updating.

### Added

- The `throttle.slowdown`, `throttle.paused` and `throttle.saturated`
  events carry `scope`, `zone` and `retry_after_ms`; `throttle.slowdown`
  also carries `previous_interval_ms`.
- A `throttle.summary` event, at most every two minutes, counts the
  refusals and the refused requests sent again.

### Fixed

- With `oauth`, a token lifetime or a stored expiry too large for the clock
  no longer makes the token due at once. A request then renewed it in a
  loop until its deadline. Such a token is now renewed only after a `401`.

The transport crates are unchanged.

## [0.5.7] - 2026-12-22

### Fixed

- A request already queued no longer loses its place when a rate-limit
  refusal or a deferral pauses the host. Since 0.5.6, such a request went
  back to the end of the queue and could fail at once on its deadline,
  typically right after the first refusal of a burst of requests at
  startup. The queued slots now move later together, in the same order
  and with the same spacing.

The transport crates are unchanged.

## [0.5.6] - 2026-12-21

### Changed

- The default interval is now two seconds, up from 1.1 seconds. Explicit
  intervals still work. At the new default, long queues can exhaust a
  request deadline sooner. Measure the effect on your workload.
- Global refusals pause the host for 2, 4, 8, 15, 30 and then 60 seconds,
  subject to longer server delays. Five quiet minutes reset escalation.
  IP refusals delay recovery. Search and User-Agent suspensions apply
  only to the affected requests or identity.

### Fixed

- A queued request checks for new deferrals and deadline expiry before
  sending. A longer global Retry-After also protects subsequent calls.

### Added

- Optional pipeline tracing separates waiting from transport time.
- The repository includes offline, loopback and opt-in live calibration
  commands with per-attempt logs and comparative reports.

The transport crates are unchanged.

## [0.5.5] - 2026-12-06

The transport crates are unchanged (`musicbrainz-api-ureq` 0.2.2,
`musicbrainz-api-reqwest` 0.2.3).

### Fixed

- A transport failure of kind `Other` no longer reads
  "transport error: transport error": `TransportError` now says
  "request failed" for that kind.

## [0.5.4] - 2026-12-06

With `musicbrainz-api-reqwest` 0.2.3 (`ReqwestTransport::from_builder`);
`musicbrainz-api-ureq` is unchanged (0.2.2).

Two fixes can make `build()` or `UserAgent::new` fail where they used to
succeed: see `Throttle::isolated()` and the User-Agent below.

### Fixed

- `musicbrainz.org` and `beta.musicbrainz.org` share one rate limiter
  (and, with `cross-process`, the slot file of musicbrainz.org). MusicBrainz
  limits the rate per IP address; with a limiter each, a process using both
  servers could send twice the allowed rate. `test.musicbrainz.org` and
  mirrors keep their own limiter.
- `UserAgent::new` refuses characters outside visible ASCII in the name,
  the version and the contact, saying why. They used to be accepted, and
  then every request failed with an obscure transport error (an HTTP
  header holds ASCII only). Transliterate the name; write an
  internationalised domain in its `xn--` form.

- `Throttle::isolated()` on musicbrainz.org now requires
  `i_have_permission_to_exceed_rate_limit()`, like disabling or loosening
  the limiter: each isolated client had the whole budget to itself, so
  several of them together exceeded the rate without any opt-in.
- `RefreshingToken`: a renewed access token is used for at least 10 s
  before the next scheduled renewal. A token endpoint answering
  `expires_in: 0` made every authenticated request renew the token in a
  loop, outside the rate limiter, until its deadline, without ever being
  sent. A token that expires sooner is renewed after the server rejects
  it (`401`, retried once).
- Text sent by a server (`error` and `help` of an error body, `error` and
  `error_description` of the token endpoint) has its control characters
  replaced with `U+FFFD` and is cut after 512 characters before it enters
  an error message, so that a log line holding the error cannot be split
  or recoloured.
- `cross-process`: on Unix, a slot file every user may write to is refused
  (coordination falls back to the process for a minute, as for any
  unusable file). Planted in a shared directory, it let anyone hold every
  request back by up to 10 minutes. A file shared with a group still works.

### Added

- `by_urls(…).send_partial()`: goes on after a failed request and returns
  a `UrlsOutcome` with the URLs found and, for each failed request, the
  positions of its URLs and the error. `send()` stays all or nothing, as
  now documented.
- `musicbrainz-api-reqwest`: `ReqwestTransport::from_builder(builder)`
  reuses the application's settings (proxy, certificates) with redirects
  disabled, so that the crate's redirect policy always applies. With
  `from_client`, a client that follows redirects is refused only after the
  redirected request was sent.

### Changed

- `SecretString`: two secrets compare in time independent of their
  contents, and the bytes are overwritten with zeros when the value is
  dropped (best effort: copies made elsewhere, such as the
  `Authorization` header, are not erased).

## [0.5.3] - 2026-12-06

The transport crates are unchanged (0.2.2).

### Changed

- `defer_until` holds requests back for one hour at most: a later moment
  is brought back to one hour, with a `tracing` warning. A corrupt stored
  value or a clock error could otherwise block every client of the host
  in the process, with no way to cancel it.

## [0.5.2] - 2026-12-06

With `musicbrainz-api-ureq` and `musicbrainz-api-reqwest` 0.2.2.

One fix can make `build()` fail where it used to succeed: a
`RefreshingToken` on a server other than musicbrainz.org now needs
`token_url(…)` for tokens without the `meba_` prefix too (see below).
Zero timeouts, also refused now, never worked.

### Fixed

- `oauth`: a token renewal is no longer cut short by the deadline of the
  request that started it; it gets the full `Timeouts::total`. A renewal
  cut short could leave the server with a rotated refresh token the client
  never received, and presenting the old one revokes every token of the
  user on metabrainz.org. The request still fails afterwards if its
  deadline has passed, and the renewed tokens are kept.
- `oauth`: a renewal that was sent but got no answer (timeout, I/O error)
  is no longer reported as retryable (`Error::is_retryable`): the server
  may have renewed the token anyway, and the message now says so. A failed
  connection stays retryable.
- `musicbrainz-api-ureq` and `musicbrainz-api-reqwest`: the body buffer
  reserved from the announced `Content-Length` is capped at 1 MiB, and
  grows with the bytes received beyond it. With a large `max_body`, a
  response announcing a huge body could reserve that much memory before
  sending a byte, or abort the process when the allocation failed.
- `musicbrainz-api-reqwest`: when the dedicated client cannot be rebuilt
  with the configured connect timeout, every request now fails with a
  `TransportError` saying so, instead of running silently with the default
  timeout.
- `build()` refuses a zero connect or total timeout
  (`ConfigError::InvalidSetting`): every attempt would have failed with a
  timeout, retries included.
- `BaseUrl::parse` removes a trailing dot from the host
  (`https://musicbrainz.org.` is `https://musicbrainz.org`) and refuses
  empty labels (`a..b`). The dotted form used to get its own rate limiter,
  doubling the rate sent to the same server, and escaped the
  `i_have_permission_to_exceed_rate_limit()` rule of musicbrainz.org.
- `oauth`: on a server other than musicbrainz.org and its sub-domains,
  `build()` now requires `RefreshingToken::token_url` for every token, as
  documented, and fails with `ConfigError::TokenUrlRequired` otherwise.
  Tokens without the `meba_` prefix used to be renewed at the server's own
  `/oauth2/token`, sending the client secret and the refresh token to a
  mirror the application had not named as a token endpoint.
- `cross-process`: after the system clock is set back (NTP correction,
  virtual machine resumed), the slot stored on the old time line no longer
  holds every request back by the size of the step (up to 10 minutes), or
  makes it fail on its deadline. A process that notices the step trusts
  the stored slot only up to one interval ahead, and logs it (`tracing`,
  info). The file format is unchanged.

### Changed

- Search pages are decoded in one pass, without an intermediate
  `serde_json::Value`: on a 273 KiB page of works, the peak heap use while
  decoding falls from 6.2 to 2.6 times the body, and the time by 40 %.
  Scores, lenient fields and error paths (`works[3].title`) are unchanged.

### Documentation

- `cross-process`: the slot file is read and written with synchronous
  calls, an async client included; keep it on a local disk.
- `submit`: a submission refused with `503` or `429` is sent again. Behind
  a proxy that may answer `503` after forwarding the request, a barcode or
  ISRC submission could open the same edit twice.
- `Client::browse` (async) has an example, like `BlockingClient::browse`.

### Internal

- The blocking and async clients share one definition of the methods they
  have in common (request builders, `with_deadline`, `defer_until`,
  submissions, the builders' `send()`): about 330 duplicated lines less,
  and a method can no longer be added to one client only. The public API
  and its documentation are unchanged.

## [0.5.1] - 2026-12-05

### Changed

- The rustdoc and code comments no longer refer to internal design notes:
  each comment now says what it means on its own.
- With `cross-process`, a client that asks for another coordination
  directory than the first client of the same host now gets a `tracing`
  warning (`cross-process coordination already uses another file for this
  host`): the limiter belongs to the host, so the first file is kept. The
  builder documents it.
- Pagination iterators and streams buffer a page's items in a
  `vec::IntoIter` instead of copying them into a `VecDeque`.

### Documentation

- The transport crates document their TLS setup: `musicbrainz-api-ureq`
  0.2.1 trusts bundled Mozilla roots (ring), `musicbrainz-api-reqwest`
  0.2.1 the system store (aws-lc-rs), and how to trust another certificate
  authority.
- `TokenSource`: `rejected` must also return quickly and never block on
  I/O.
- README: crates.io and docs.rs badges, every error kind and its helpers,
  a section on timeouts, retries and body size with their defaults, and
  the redirect policy.

### Dependencies

- `fs4` 1.1.1 (`cross-process`).

## [0.5.0] - 2026-12-05

### Changed (breaking)

- One naming rule for the configuration values `Timeouts`, `RetryPolicy`
  and `Throttle`: `with_*` sets, the plain name reads.
  - `Timeouts::connect(d)` and `total(d)` become `with_connect(d)` and
    `with_total(d)`; `connect_timeout()` and `total_timeout()` become
    `connect()` and `total()`.
  - `RetryPolicy::max_attempts(n)`, `max_retry_after(d)` and
    `backoff(base, cap)` become `with_max_attempts`, `with_max_retry_after`
    and `with_backoff`; new getters `max_attempts()`, `max_retry_after()`
    and `backoff()`.
  - `Throttle::interval(d)` becomes `with_interval(d)`; new getter
    `interval()`.
- `Error::InvalidInput::what` is an `InputKind` (`Identifier`, `Includes`,
  `Filters`, `SearchQuery`, `UrlLookup`, `CollectionRequest`,
  `Submission`, `Tag`, `Rating`) instead of a string. An identifier that
  does not parse is `InputKind::Identifier`, and the reason names it.
- New `Error::Internal` for a state the crate should never reach (a bug to
  report). It was reported as `InvalidInput` before.
- `ids::Collection` is gone: use `model::Collection`, the collection
  model, which is also the kind of `Mbid<Collection>`.
- `InvalidLimit`'s field is private: read it with `value()`.
- `musicbrainz-api-ureq` and `musicbrainz-api-reqwest` 0.2.0 go with this
  version. A reqwest client that cannot be built is a `TransportError` of
  kind `Other` (it was always `Tls`).

### Changed

- `BlockingClient::submit` no longer requires the submission to be `Sync`.
- A decoding error of an ISRC/ISWC lookup, a disc ID lookup or a URL
  lookup now names the JSON path where it occurred (e.g.
  `recordings[0].title`), as the other endpoints already did. A
  relationship whose target does not decode names the path inside the
  target (e.g. `artist.name: invalid type…`).
- An unreadable OAuth token response keeps the JSON error as its
  `source()`; the message is now "unreadable token response".
- The transport crates size the body buffer from `content-length`, capped
  by the body limit, instead of growing it from empty.

### Internal

- A decoding benchmark (`cargo bench --bench decode`) measures time and
  peak heap on the largest fixtures: about 1 to 2 ms for 270 to 450 KiB,
  with a peak heap of 1.4× to 6.2× the body. Against the rate limit of
  one request per second, streaming the decoding is not worth it.
- Every include of every include enum is checked against the list of API
  names.

## [0.4.2] - 2026-12-05

### Security

- Redirects are followed only within the origin of the request, or from
  HTTP up to HTTPS on the same host and port. A `307`/`308` to another
  host used to resend the body (a submission) and the User-Agent (your
  contact) there. It is now `Error::Redirect`.
- `cross-process`: on Unix, the slot file is opened without following a
  symbolic link and must be a regular file; a new file is `0600` and a
  new directory `0700`. In a shared directory, a link could make the
  crate truncate a file of the user.
- `musicbrainz-api-reqwest` 0.1.2: with `ReqwestTransport::from_client`,
  a response reached through a redirect the application client followed
  itself is refused, since it bypassed the crate's redirect policy.

### Changed

- Higher minimum versions of a few dependencies (`percent-encoding` 2.3.1,
  `serde` 1.0.221, `thiserror` 2.0.21, `futures-core` 0.3.34, `libc`
  0.2.191 for `cross-process` on Unix): the
  previous ones did not build together with the rest of the graph. CI now
  checks the lowest allowed versions.

### Fixed

- Submission bodies keep carriage returns, and tabs and line breaks in
  attribute values, which an XML parser used to normalise (an edit note
  written with `\r\n` reached the server with `\n` only).

## [0.4.1] - 2026-12-05

### Added

- `TokenError::transient` and `TokenError::is_transient`: a token source
  can mark a failure that may pass on a new attempt.
  `Error::is_retryable()` is `true` for such an `Error::Token`.
- `BlockingTransport::configure` and `AsyncTransport::configure`, called
  once by `build()` with the client's timeouts, for transports that fix
  some of them at construction. The default does nothing.

### Fixed

- `cross-process`: waiting for the slot file lock no longer blocks the
  thread. While another process holds the lock, the request waits a few
  milliseconds like for any slot, so an async client yields to its runtime
  instead of freezing it for up to 500 ms.
- `cross-process`: a failure (unusable file, lock held for more than
  500 ms) suspends the coordination for one minute instead of for the
  life of the process. Only the first failure of a series is a warning;
  `cross-process coordination restored` (info) tells when it works again.
- `cross-process`: during a saturation, the slot written for the next
  probe (up to 5 minutes ahead) was taken for a clock jump by the other
  processes, which then sent at once. Only a slot more than 10 minutes
  ahead is ignored now.
- A token renewal that failed on the network keeps its cause
  (`source()` of the `TokenError` is the `TransportError`) and is
  retryable when the transport error is transient. A `429` or `5xx` from
  the token endpoint is retryable too; a refusal of the refresh token is
  not.
- `musicbrainz-api-reqwest` 0.1.1: the connect timeout set with
  `Timeouts::connect` is applied. It stayed at 10 s, because reqwest fixes
  it per client. A client passed to `ReqwestTransport::from_client` keeps
  its own.

## [0.4.0] - 2026-12-04

### Added

- `HttpRequest::new`, `with_header`, `with_body` and `Body::new`, to test a
  transport of your own.

### Changed (breaking)

- `Error::BadRequest`, `Error::NotFound`, `Error::Unauthorized`,
  `Error::Server` and `Error::UnexpectedStatus` are replaced by one
  variant, `Error::Status { status, message, help, body_excerpt,
  retry_after, .. }`, for every error status other than a rate-limit
  refusal. `401` and `403` are no longer merged: `is_unauthorized()` (sign
  in again) and `is_forbidden()` (missing scope) tell them apart, and
  `status()` gives the code. `is_not_found()` and `is_retryable()` keep
  their meaning.
- Refused redirects (more than 5, an unusable `Location`, HTTPS to HTTP)
  are `Error::Redirect { reason, .. }` instead of `Error::InvalidInput`.
- Every struct variant of `Error` is `#[non_exhaustive]`: match them with
  `{ .., }`, and fields can be added within a major version.
- The transports leave this crate: the blocking transport is in the new
  crate [`musicbrainz-api-ureq`](https://crates.io/crates/musicbrainz-api-ureq),
  the async one in
  [`musicbrainz-api-reqwest`](https://crates.io/crates/musicbrainz-api-reqwest).
  Each follows the breaking versions of its HTTP library, so moving to a
  new `ureq` or `reqwest` never forces a new major version of
  `musicbrainz-api`, which exposes no type of either any more.
  - The `ureq` and `reqwest` features are removed; the default features
    are `blocking` only.
  - `BlockingClient::builder()` becomes `musicbrainz_api_ureq::builder()`,
    `Client::builder()` becomes `musicbrainz_api_reqwest::builder()?`.
    `BlockingClient` and `Client` have no default transport type any more:
    `musicbrainz_api_ureq::BlockingClient` and
    `musicbrainz_api_reqwest::Client` name the usual ones.
  - `UreqTransport` and `ReqwestTransport` (with `from_agent` and
    `from_client`) move to those crates, which re-export `ureq` and
    `reqwest`.
  - `DefaultTransport` is replaced by `NoTransport`: `build()` needs a
    transport, checked at compile time.
- `Pages`, `Items`, `PageStream` and `ItemStream` lose their lifetime
  parameter: they hold a clone of the client instead of a borrow, so a
  function can return them and they can move to another thread or task
  (`tokio::spawn`).

### Fixed

- A deadline beyond the clock's range (`deadline(Duration::MAX)`) no longer
  makes every request fail at once with `NoSlotBeforeDeadline`: it is taken
  as a deadline far in the future.
- When a probe ends a saturation, the slots handed out next keep at least
  one interval away from the slots still held from the saturation, instead
  of possibly falling a few milliseconds from one of them.
- Documentation: supported versions in `SECURITY.md`, the `tracing`
  feature (its events are now listed in the README), the fate of the slot
  when a `PageStream` is dropped, and the fixture recording command.

### Added

- `guide` module: recipes for an artist's whole catalogue, tagging a CD
  from its disc ID, and respecting the rate limit in a multi-threaded
  service or across processes. The examples are compiled with the tests.

### Changed

- `Endpoint` and `PagedEndpoint` document that they stay open: a method
  added within 1.x always has a default.
- The CI compares the public API with the latest release
  (`cargo semver-checks`), and a test pins the `Send`, `Sync` and `Unpin`
  guarantees of the main public types.

## [0.3.0] - 2026-12-04

### Added

- `auth::TokenSource` and `ClientBuilder::token_source`: the bearer token is
  asked for just before each authenticated request; after a `401`, the
  source is told and, if it has a new token, the request is retried once,
  through the rate limiter. `oauth_token` installs a fixed token.
- `Error::Token`: the token source could not supply a token; nothing was
  sent.
- `user-tags`, `user-ratings` and `user-genres` includes (`UserTags`,
  `UserRatings`, `UserGenres`) wherever `tags`, `ratings` and `genres`
  exist, decoded into `user_tags`, `user_rating` and `user_genres`
  (`UserTag`, `UserRating`, `UserGenre`). They need a token, checked
  before anything is sent.
- `collections` and `user-collections` includes on a release lookup
  (`ReleaseInc::Collections`, `ReleaseInc::UserCollections`): the
  collections that hold the release, decoded into `Release::collections`;
  the second one adds the user's private collections and needs a token.
- `submit` feature and module: `TagVotes` (explicit upvote, downvote,
  withdraw), `TagReplacement` (the user's upvoted tags on an entity become
  exactly a list), `Ratings` (0 to 100), `Barcodes` and `Isrcs` (edits, with
  an optional edit note), sent with `client.submit(&…)`; and
  `add_to_collection` / `remove_from_collection`, split into requests of at
  most 400 entities and 16 KiB, reported in a `BatchOutcome`. Each is checked
  locally before sending (tag names, rating range, token).
- `ids::Gtin`: an EAN/UPC barcode with its check digit verified.
- `UserAgent::submission_client()`: the `client` parameter of submissions
  (`name-version`), derived from the User-Agent.
- `Endpoint::submission()`, a provided method: a submission carries the
  `client` parameter.
- `oauth` feature: `auth::RefreshingToken` and `auth::OAuthTokens`,
  installed with `ClientBuilder::refreshing_token`. The access token is
  renewed with the refresh token a minute before it expires and after a
  `401`, through the client's own transport, one renewal at a time; a
  callback receives the new tokens (refresh tokens rotate on metabrainz.org).
  The token endpoint follows the server and the token (`meba_` tokens on
  metabrainz.org or test.metabrainz.org), or is set with `token_url`. A
  refused refresh token fails every later request with `Error::Token`,
  without sending it.
- `ConfigError::TokenUrlRequired`: the token endpoint of a `meba_` token
  cannot be derived for a server other than musicbrainz.org.

## [0.2.1] - 2026-12-03

### Added

- `with_deadline(Duration)` on both clients: a handle on the same client
  whose requests end within a shorter deadline, for one call or a group of
  calls, without building another client.

### Fixed

- A request cancelled while it waits for its slot (a dropped future, a
  timeout around it) gives the slot back when it ends the queue, instead
  of leaving dead time for every later request. A slot followed by a held
  or sent one, or one pushed back by a slowdown or a deferral, stays taken:
  the rate is never exceeded.

## [0.2.0] - 2026-12-02

### Added

- `AsyncTransport::now()`, a provided method that defaults to
  `Instant::now()`: the async client reads the time from the transport, on
  the clock its `sleep` waits on.
- `RateLimitCause` and a `cause` field in `Error::RateLimited`: `Refused`
  when the server refused the request, `NoSlotBeforeDeadline` when the
  limiter's next slot came after the deadline.
- `defer_until(SystemTime)` on both clients: holds back every request of
  the client's limiter until a given moment, for instance to honour a
  server delay stored before a restart.
- Documentation of the async client on a custom transport
  (`ClientBuilder::new_async().transport(…)`) in the README and the
  rustdoc, of `RateLimitCause` and of the rate settings; how to enable
  features in `Cargo.toml`.

### Changed

- An HTTP `429` (from a mirror or a proxy) is handled like a `503`: the
  limiter slows down, the request is retried (writes included, as it was
  not processed), and a final one becomes `Error::RateLimited`. It was an
  `UnexpectedStatus` before.
- A shared limiter applies the strictest settings among the clients of its
  host that are still alive, instead of the strictest ever requested in the
  process. Dropping a client (with its clones and in-flight requests)
  withdraws its interval, so an application can lower its interval again
  by replacing its client.

### Fixed

- Under tokio's paused time, waits no longer pile up: `ReqwestTransport`
  reads tokio's clock, so the limiter and the deadline see the time its
  sleeps let pass.
- A request that fails on its deadline without any refusal no longer says
  "rate limited by the server": the message now says that the next request
  slot comes after the deadline.
- `endpoint::parse_json` and the endpoints' `parse` read an HTTP-date
  `Retry-After` in a `503`, as the client's retry loop already did; they
  only read whole seconds before.

## [0.1.0] - 2026-12-02

First published version.

### Added


- Blocking client (`ureq`, default) and async client (`reqwest`, tokio),
  with custom transports through the `BlockingTransport` and
  `AsyncTransport` traits. The client cannot be built without a User-Agent.
- Lookup, browse and search of artists, releases, release groups,
  recordings and labels.
- Includes typed per entity, with `rels` and dependency checks before the
  request; release type and status filters.
- Browse restricted at compile time to the links MusicBrainz supports.
- Automatic pagination: `pages()` / `items()` iterators, and streams for
  the async client.
- Typed Lucene query builders with escaped values, and raw queries.
- Typed identifiers (`Mbid<Artist>`), partial dates, ISO codes, own
  `Timestamp` type with an optional `jiff` conversion (`jiff_1`).
- Tolerant models: unknown values are kept as `Unknown(String)`, never an
  error.
- Rate limiting shared by the whole process: 1 request every 1.1 s, no
  burst, retries included; slows down on `503` and recovers after 10
  successes or 15 s without `503`; detects external saturation and then only
  sends spaced probes (`Error::RateLimited { saturated: true, .. }`).
- `RateLimitScope` in `Error::RateLimited` and `RateLimitInfo`: tells a
  server-wide limit (MusicBrainz or its search server busy for everybody)
  from the IP limit, from the `X-RateLimit-Zone` header.
- Rate-limit refusals do not use up retry attempts while a limiter is
  active: only the deadline bounds them.
- Rate shared between the processes of a machine (`cross-process`).
- `tracing` events for the rate limiter.
- Lookup of areas, events, genres, instruments, places, series, works and
  URLs, with their own typed includes (`AreaInc`, `EventInc`…).
- Browse of events (by area, artist, collection, event, place), places (by
  area, collection), works (by artist, collection), and areas, genres,
  instruments and series (by collection), with their browse includes.
- Lookups by code: `by_isrc` (recordings) and `by_iswc` (works), with the
  validated `Isrc` and `Iswc` types; an unknown code gives an empty list.
- `by_disc_id` and `by_toc`, with the validated `DiscId` and `Toc` types:
  the result tells a known disc (with its releases), a CD stub, releases
  matching the table of contents, or no match.
- Search of CD stubs, annotations and tags (`CdStubQuery`,
  `AnnotationQuery`, `TagQuery`).
- `by_urls`: the URLs known to MusicBrainz among any number of URLs, in
  requests of 100; unknown URLs are left out, never an error.
- `genres()`: every genre, page by page (`send`, `pages`, `items`), and
  `genre_names()`: every genre name in one plain-text request.
- Collections, read only: `collection(id)` (the `Collection` model: name,
  owner, entity type, size), `collections_of(&editor)` with
  `include_private()` (authentication required), browse of collections by
  area, artist, event, label, place, recording, release, release group and
  work, and the validated `EditorName` type.
- Typed search queries for areas, events, instruments, places, series,
  works and URLs (`AreaQuery`, `EventQuery`…), from the search server's
  schemas.

[Unreleased]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.10...HEAD
[0.5.10]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.9...v0.5.10
[0.5.9]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.8...v0.5.9
[0.5.8]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.7...v0.5.8
[0.5.7]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.6...v0.5.7
[0.5.6]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.5...v0.5.6
[0.5.5]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.4...v0.5.5
[0.5.4]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.3...v0.5.4
[0.5.3]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.2...v0.5.3
[0.5.2]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.1...v0.5.2
[0.5.1]: https://github.com/tagwire/musicbrainz-api/compare/v0.5.0...v0.5.1
[0.5.0]: https://github.com/tagwire/musicbrainz-api/compare/v0.4.2...v0.5.0
[0.4.2]: https://github.com/tagwire/musicbrainz-api/compare/v0.4.1...v0.4.2
[0.4.1]: https://github.com/tagwire/musicbrainz-api/compare/v0.4.0...v0.4.1
[0.4.0]: https://github.com/tagwire/musicbrainz-api/compare/v0.3.0...v0.4.0
[0.3.0]: https://github.com/tagwire/musicbrainz-api/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/tagwire/musicbrainz-api/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/tagwire/musicbrainz-api/compare/v0.1.0...v0.2.0
[0.1.0]: https://github.com/tagwire/musicbrainz-api/releases/tag/v0.1.0
