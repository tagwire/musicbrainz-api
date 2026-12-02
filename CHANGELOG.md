# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project
adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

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

### Fixed

- Relationships in search results, which have no `target-type` (it is
  inferred from the target's key), and the `relation-list` groups of area
  and URL search results.
- 42 medium formats were missing from `MediumFormat` (`Reel-to-reel`,
  `8cm CD`…): they were decoded as `Unknown`.

### Changed

- `ids::Collection` is now the collection model (re-exported from
  `model::Collection`) instead of an empty marker type; `Mbid<Collection>`
  is unchanged.
- A browse that requests a `user-*` include now requires a token, like a
  lookup.
- `Area`, `Url`, `Series`, `Instrument`, `ReleaseEvent` and `Disc` no
  longer implement `Eq`: they now hold relationships, ratings or releases.
- `Searchable` no longer requires `Entity`: search-only results have no
  MBID lookup.

## [0.1.0] - Unreleased

First version. Not published on crates.io.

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
