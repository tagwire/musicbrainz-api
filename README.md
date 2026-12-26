# musicbrainz-api

[![CI](https://github.com/tagwire/musicbrainz-api/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/tagwire/musicbrainz-api/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/musicbrainz-api.svg)](https://crates.io/crates/musicbrainz-api)
[![docs.rs](https://img.shields.io/docsrs/musicbrainz-api)](https://docs.rs/musicbrainz-api)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue.svg)](#license)
[![MSRV 1.85](https://img.shields.io/badge/MSRV-1.85-orange.svg)](#minimum-supported-rust-version)

Rust client for the [MusicBrainz](https://musicbrainz.org) web service
(WS/2), built on its public documentation. An independent project, not
affiliated with the MetaBrainz Foundation.

> **Status: pre-release (0.5).** Read access to every MusicBrainz entity:
> lookup, browse and search; with an OAuth2 token, the user's own data and
> submissions (tags, ratings, barcodes, ISRCs, collections), with tokens
> renewed automatically. The API may still change before 1.0: breaking
> changes and how to upgrade are listed in the [changelog](CHANGELOG.md).

## Why another client

- **Reliable rate limiting.** MusicBrainz allows about one request per second
  *per IP*, and answers every request of an IP with `503` beyond that. This
  crate shares one limiter per host across the whole process (every client,
  blocking or async, every clone, every thread; `musicbrainz.org` and
  `beta.musicbrainz.org` count as one host), spaces requests by 2 s
  without bursts, routes retries through the limiter, and slows down
  automatically when the server answers `503`.
- **I/O-free core.** Request building, retries, rate limiting and parsing are
  pure code, tested with a simulated clock. Transports only send, receive and
  sleep: `ureq` (blocking), `reqwest` (async, tokio), or your own. They live
  in their own crates, so a new version of `ureq` or `reqwest` never forces
  a new major version of this one.
- **Types that prevent mistakes.** `Mbid<Artist>` is not an `Mbid<Release>`,
  includes are typed per entity, and a client cannot be built without a
  User-Agent.
- **Tolerant models.** An unknown value from the API never fails a response.

## Installation

The client and its transport are two crates. For the blocking client,
over [`ureq`](https://crates.io/crates/ureq):

```toml
[dependencies]
musicbrainz-api = "0.5"
musicbrainz-api-ureq = "0.2"
```

For the async client, over [`reqwest`](https://crates.io/crates/reqwest)
and tokio:

```toml
[dependencies]
musicbrainz-api = { version = "0.5", default-features = false, features = ["async"] }
musicbrainz-api-reqwest = "0.2"
```

Each transport crate follows the breaking versions of its HTTP library;
`musicbrainz-api` itself exposes no type of either. Any other HTTP client
can be plugged in through the `BlockingTransport` or `AsyncTransport`
trait (see [Your own async transport](#your-own-async-transport)).

The two transports do not trust the same certificates: `musicbrainz-api-ureq`
uses bundled Mozilla roots, `musicbrainz-api-reqwest` the system store (see
the TLS section of each crate when a company proxy re-signs HTTPS traffic).

## Coverage

| | Lookup | Browse | Search |
|---|:-:|:-:|:-:|
| Artist | ✅ | ✅ | ✅ |
| Release | ✅ | ✅ | ✅ |
| Release group | ✅ | ✅ | ✅ |
| Recording | ✅ | ✅ | ✅ |
| Label | ✅ | ✅ | ✅ |
| Event, place, work | ✅ | ✅ | ✅ |
| Area, instrument, series | ✅ | by collection | ✅ |
| Genre | ✅ | by collection | |
| Collection | ✅ | by editor, area, artist, event, label, place, recording, release, release group, work | |
| URL | ✅ | | ✅ |

Recordings and works are also found by code: `client.by_isrc(isrc)`,
`client.by_iswc(iswc)`; URLs by their text: `client.by_urls(urls)` (any
number, sent 100 per request); discs by disc ID or table of contents:
`client.by_disc_id(id)`, `client.by_toc(toc)`. CD stubs, annotations and
tags can be searched. Every genre is listed by `client.genres()` (pages,
like a browse) or `client.genre_names()` (names only, in one request).
Collections can be read: `client.collection(id)` describes one,
`client.collections_of(&editor)` lists an editor's collections, and their
content is browsed like any linked entity (`browse::<Release>().by(id)`).
With a token, the `user-*` includes return the user's own tags, genres and
ratings, and `include_private()` their private collections. A release
lookup lists the collections that hold the release (`ReleaseInc::Collections`;
`ReleaseInc::UserCollections` adds the user's private ones). With the
`submit` feature, tags, ratings, barcodes and ISRCs can be submitted, and
entities added to or removed from a collection.

## Examples

Every application must identify itself with a User-Agent: a name, a
version and a contact (e-mail or URL). `build()` is not available without
one.

### Lookup

```rust,no_run
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    let artist = client
        .lookup(nirvana)
        .with(ArtistInc::Aliases)
        .with(Rel::Url)
        .send()?;
    println!("{} ({:?})", artist.name, artist.country);
    Ok(())
}
```

Includes are typed per entity: `ArtistInc::Recordings` does not compile on
a release lookup, and dependencies between includes are checked before any
request is sent.

### Browse, with automatic pagination

```rust,no_run
use musicbrainz_api::model::{ReleaseGroup, ReleaseGroupType};
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    // Every album, page after page (100 per request), at the allowed rate.
    for album in client
        .browse::<ReleaseGroup>()
        .by(nirvana)
        .release_group_type(ReleaseGroupType::Album)
        .items()
    {
        let album = album?;
        let year = album.first_release_date.map(|d| d.to_string());
        println!("{} {}", year.unwrap_or_default(), album.title);
    }
    Ok(())
}
```

`by` accepts only the entities MusicBrainz can browse by: browsing
release groups by a label is a compile error. Use `.send()` for a single
page, `.pages()` for whole pages.

### Search

```rust,no_run
use musicbrainz_api::model::{CountryCode, Release};
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    // release:"nevermind" AND artist:"nirvana" AND country:"US"
    let query = ReleaseQuery::new()
        .release("nevermind")
        .artist("nirvana")
        .country("US".parse::<CountryCode>()?);
    let page = client.search::<Release>(query).limit(Limit::of::<10>()).send()?;
    println!("{} results", page.count);
    for hit in page.items {
        println!("{:3} {} ({})", hit.score, hit.item.title, hit.item.id);
    }
    Ok(())
}
```

Values are always quoted and escaped, so user input cannot change the
meaning of the query. `SearchQuery::raw` accepts hand-written Lucene.

### Async

With `musicbrainz-api-reqwest` (tokio runtime):

```rust,no_run
use musicbrainz_api::prelude::*;

#[tokio::main]
async fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_reqwest::builder()?
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    let artist = client.lookup(nirvana).send().await?;
    println!("{}", artist.name);
    Ok(())
}
```

`pages()` and `items()` return a `futures_core::Stream`. Blocking and async
clients of the same process share one rate limiter.

### Your own async transport

With the `async` feature, bring your own HTTP client
and runtime by implementing `AsyncTransport`, then build the client with
`ClientBuilder::new_async()`:

```rust,no_run
use std::future::Future;
use std::time::Duration;

use musicbrainz_api::ClientBuilder;
use musicbrainz_api::config::Timeouts;
use musicbrainz_api::prelude::*;
use musicbrainz_api::transport::{AsyncTransport, HttpRequest, RawResponse, TransportError};

struct MyTransport;

impl AsyncTransport for MyTransport {
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> impl Future<Output = Result<RawResponse, TransportError>> + Send {
        let _ = (req, timeouts, max_body);
        // Send the request without following redirects, within the
        // timeouts, reading at most `max_body` bytes; return every status
        // as `Ok(RawResponse)`.
        async { todo!() }
    }

    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(d) // your runtime's timer
    }
}

fn main() -> Result<(), musicbrainz_api::Error> {
    let _client = ClientBuilder::new_async()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .transport(MyTransport)
        .build()?;
    Ok(())
}
```

If `sleep` waits on a runtime clock that can differ from the system clock,
such as tokio's paused time in tests, also implement `now()` on that
clock (`tokio::time::Instant::now().into_std()`), so that the limiter sees
the time the sleeps let pass.

### Errors

```rust,no_run
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    let id: Mbid<Artist> = "00000000-0000-0000-0000-000000000000".parse()?;
    match client.lookup(id).send() {
        Ok(artist) => println!("{}", artist.name),
        Err(e) if e.is_not_found() => println!("no such artist"),
        Err(Error::RateLimited { saturated: true, .. }) => {
            println!("MusicBrainz refuses this IP for now; try again later");
        }
        Err(e) => return Err(e),
    }
    Ok(())
}
```

Rate-limit responses (`503`, or `429` from a mirror or a proxy), timeouts
and `502`/`504` are retried automatically, within a deadline (120 s by
default). `Error::RateLimited { cause, .. }` tells whether the server
refused the request (`RateLimitCause::Refused`) or whether the next request
slot came after the deadline (`RateLimitCause::NoSlotBeforeDeadline`). In
both cases the limiter has already slowed down: no back-off of your own is
needed.

Other errors say where they come from. `Error::InvalidInput { what, .. }`
is a request refused before sending; `what` is an `InputKind` (identifier,
includes, search query, submission…). `Error::Decode { path, .. }` gives the
JSON path of the field that could not be read and an excerpt of the body.
`Error::Status`, `Error::Token`, `Error::Transport` and `Error::Redirect`
come from the server, the token source and the network.
`e.is_retryable()` tells whether a later attempt may succeed, and
`is_not_found()`, `is_unauthorized()` and `is_forbidden()` name the common
statuses.

### Rate settings

`Throttle::shared().with_interval(…)` overrides the default interval of 2 s. Clients
of a host share the strictest interval among those still alive: to change
it while running, build a new client and drop the old one. To honour a
server delay stored before a restart, call `client.defer_until(time)`: no
request goes out through the client's limiter before that moment (one hour
ahead at most: a later moment is capped). To fit one request into the time
left by a larger budget, use
`client.with_deadline(left)`: a handle on the same client whose requests
end at most `left` after they start (never later than the client's own
deadline), and fail at once when the next slot comes too late.

### Timeouts, retries and body size

```rust,no_run
use std::time::Duration;
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .timeouts(Timeouts::default().with_connect(Duration::from_secs(5)))
        .retry(RetryPolicy::default().with_max_attempts(5))
        .deadline(Duration::from_secs(300))
        .max_body(64 * 1024 * 1024)
        .build()?;
    Ok(())
}
```

By default, a connection must open within 10 s and an attempt end within
30 s. A failed request is tried at most 3 times in all, with an
exponential back-off (full jitter) from 1 s to 30 s; `503` refusals do not
count, since the rate limiter spaces them. A `Retry-After` longer than 60 s
fails the request with `Error::RateLimited` instead of sleeping. The whole
call, retries and waiting for a slot included, ends within 120 s, and a
body larger than 32 MiB is refused. Configuration values follow
one rule: `with_*` sets, the plain name reads (`timeouts.connect()`).

Redirects are followed only on the same origin, or from HTTP to HTTPS on
the same host and port: a request, its body and its User-Agent never
reach another server. Tokens are never logged, and their `Debug` output is
redacted.

### Your own tags, genres and ratings

The `user-*` includes return the authenticated user's own votes. They need
an OAuth2 access token (scopes `tag`, `rating`; `musicbrainz:tag`,
`musicbrainz:rating` for an application registered on MetaBrainz). Getting
the token (authorization page, browser) is up to the application.

```rust,no_run
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .oauth_token(SecretString::new(std::env::var("MB_TOKEN").unwrap_or_default()))
        .build()?;

    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    let artist = client
        .lookup(id)
        .with(ArtistInc::UserTags)
        .with(ArtistInc::UserRatings)
        .send()?;
    for tag in artist.user_tags.unwrap_or_default() {
        println!("{}", tag.name);
    }
    Ok(())
}
```

`ReleaseInc::UserCollections` needs the `collection` scope
(`musicbrainz:collection` on MetaBrainz).

### Tokens that renew themselves

An access token lasts an hour. With the `oauth` feature, a
`RefreshingToken` renews it with the refresh token, a minute before it
expires and after a `401` (the request is then retried once). The renewal
goes through the client's own transport, one at a time. Tokens starting with
`meba_` (applications registered on MetaBrainz) are renewed on
`metabrainz.org`, or on `test.metabrainz.org` for `test.musicbrainz.org`;
older ones on the MusicBrainz server itself. With any other server (a
mirror), name the token endpoint with `token_url(…)`: the renewal sends the
client secret, and `build()` refuses to guess where.

```rust,no_run
# #[cfg(feature = "oauth")]
# fn main() -> Result<(), Box<dyn std::error::Error>> {
use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
use musicbrainz_api::prelude::*;

# fn load_tokens() -> OAuthTokens { unimplemented!() }
# fn save_tokens(_: &OAuthTokens) {}
let token = RefreshingToken::new(
    "my-client-id",
    SecretString::new(std::env::var("MB_CLIENT_SECRET")?),
    load_tokens(),               // stored after the user signed in
    |new: &OAuthTokens| save_tokens(new), // after each renewal
);
let client = musicbrainz_api_ureq::builder()
    .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    .refreshing_token(token)
    .build()?;
# Ok(())
# }
# #[cfg(not(feature = "oauth"))]
# fn main() {}
```

On metabrainz.org, **each renewal issues a new refresh token**, and
presenting an old one revokes every token of the user for the application:
always store the tokens the callback receives, and never share a refresh
token between processes. A renewal is never cut short by the request's
deadline (it gets the full total timeout), and one that got no answer is
reported as not retryable, since the server may have rotated the refresh
token anyway. The renewal sends the client secret: this suits
applications running on a server. An installed application renews through
its own backend and gives the client a `TokenSource` of its own
(`token_source(…)`); after a `401`, the request is retried once with the
source's new token. Signing the user in (authorization page, browser,
code exchange) stays up to the application.

### Submissions

The `submit` feature sends tags, ratings, release barcodes and recording
ISRCs, and changes the content of the user's collections. Each needs a
token with the matching scope; nothing is sent when a value is invalid or
the token is missing. The `client` parameter MusicBrainz requires is taken
from the User-Agent (`MyTagger-1.2.0`).

```rust,no_run
# #[cfg(feature = "submit")]
# fn main() -> Result<(), musicbrainz_api::Error> {
use musicbrainz_api::model::{Collection, Release};
use musicbrainz_api::prelude::*;
use musicbrainz_api::submit::{Ratings, TagVotes};

let client = musicbrainz_api_ureq::builder()
    .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    .oauth_token(SecretString::new(std::env::var("MB_TOKEN").unwrap_or_default()))
    .build()?;

let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
client.submit(
    &TagVotes::new()
        .upvote(nirvana, ["grunge", "rock"])
        .withdraw(nirvana, ["seattle"]),
)?;
client.submit(&Ratings::new().rate(nirvana, 80))?; // 0 to 100: 4 stars

let shelf: Mbid<Collection> = "f34c079d-374e-4436-9448-da92dedef3cd".parse()?;
let releases: Vec<Mbid<Release>> = vec!["b52a8f31-b5ab-34e9-92f4-f5b7110220f0".parse()?];
let outcome = client.add_to_collection(shelf, &releases)?; // 400 per request
assert!(outcome.is_complete());
# Ok(())
# }
# #[cfg(not(feature = "submit"))]
# fn main() {}
```

`TagVotes` changes only the tags it names. Its counterpart
`TagReplacement` makes the user's upvoted tags on an entity exactly the
list given, withdrawing the others: the API's behaviour when no vote is
given, a type of its own here so that it is never chosen by accident.
`Barcodes` (GTIN checked locally) and `Isrcs` open edits, which need an
account with a verified e-mail address. A submission refused by the rate
limiter (`503`, `429`) is sent again, as MusicBrainz refuses it before
processing; behind a proxy that may answer `503` after forwarding the
request, an edit could then be opened twice.

| Submission | Scope (MusicBrainz) | Scope (MetaBrainz) |
|---|---|---|
| `TagVotes`, `TagReplacement` | `tag` | `musicbrainz:tag` |
| `Ratings` | `rating` | `musicbrainz:rating` |
| `Barcodes` | `submit_barcode` | `musicbrainz:submit_barcode` |
| `Isrcs` | `submit_isrc` | `musicbrainz:submit_isrc` |
| `add_to_collection`, `remove_from_collection` | `collection` | `musicbrainz:collection` |

To try submissions without touching real data, point the client at
`BaseUrl::parse("https://test.musicbrainz.org")`, with an account and an
application of `test.metabrainz.org`.

### Several processes on one machine

The limiter is shared by the whole process. When several processes query
MusicBrainz from the same machine (a CLI run in parallel, workers…), enable
the `cross-process` feature and call `coordinate_across_processes()` on the
builder: they then share the rate through a locked file. A request never
blocks on that lock: while another process holds it, the request waits a
few milliseconds like for any slot (an async client yields to its runtime).
If the file cannot be used, each process falls back to its own limiter and
tries the file again a minute later. The file is read and written with
synchronous calls, an async client included: keep it on a local disk, not a
network share.

A shorter name is one line away: `use musicbrainz_api as mb;`.

## If you keep receiving 503

With the limiter enabled, consecutive global refusals pause the host for
3, 5, 9, 15, 31 and then 61 seconds. A longer server delay or existing
host spacing takes precedence. A successful probe resets the sequence.
The IP interval stays independent. An IP refusal prevents interval
recovery for one minute.
A search refusal pauses only requests with a `query` parameter for at
least 30 seconds. A User-Agent refusal ends the call and suspends the
same identity for at least five minutes. These pauses are shared within
the process by clients using the same limiter.

The error identifies the reported limit in
`Error::RateLimited { scope, .. }`:

- `RateLimitScope::Global`: the MusicBrainz server is busy for **every**
  client ("The MusicBrainz web server is currently busy"). Nothing on your
  side causes it; it passes by itself, sometimes after several minutes.
- `RateLimitScope::Search`: the same for the search server only; lookups
  and browses may still pass.
- `RateLimitScope::Ip`: your **IP address** exceeds about one request per
  second. The budget is shared by everything behind that address: look for
  other software querying MusicBrainz on your network (Picard, beets,
  Lidarr, media servers…), several processes of your own (enable
  `cross-process`), or an IPv4 address shared by your Internet provider.

In every case the crate slows down. When the refusals persist even at the
slowest rate, it only sends spaced probe requests until they stop, and
reports `Error::RateLimited { saturated: true, .. }`.

## Features

| Feature | Default | Effect |
|---|:-:|---|
| `blocking` | ✅ | `BlockingClient` and the `BlockingTransport` trait (transport: `musicbrainz-api-ureq`) |
| `async` | | Async `Client` and the `AsyncTransport` trait (transport: `musicbrainz-api-reqwest`) |
| `tracing` | | Rate-limiter events under the `musicbrainz_api::throttle` target; never tokens nor bodies |
| `cross-process` | | Rate shared between the processes of a machine (locked file) |
| `submit` | | Submissions: tags, ratings, barcodes, ISRCs, collection contents |
| `oauth` | | `RefreshingToken`: access tokens renewed with their refresh token |
| `jiff_1` | | Conversion from `Timestamp` to `jiff::Timestamp` |

Features are enabled in `Cargo.toml`; see [Installation](#installation) for
the async client. Listed features are added to the default ones, for
example to keep the blocking client and enable `tracing`:

```toml
[dependencies]
musicbrainz-api = { version = "0.5", features = ["tracing"] }
```

With `tracing`, the rate limiter emits these events under the
`musicbrainz_api::throttle` target (no spans):

| Event | Level | Fields |
|---|---|---|
| `throttle.refused` | debug | `scope`, `zone` |
| `throttle.paused` | warn | `scope`, `zone`, `retry_after_ms`, `pause_ms` |
| `throttle.slowdown` | warn | `scope`, `zone`, `retry_after_ms`, `previous_interval_ms`, `interval_ms` |
| `throttle.recovered` | info | `interval_ms` |
| `throttle.saturated` | warn | `scope`, `zone`, `retry_after_ms`, `probe_interval_s` |
| `throttle.desaturated` | info | |
| `throttle.summary` | info | `refused`, `retried`, `window_s` |
| cross-process coordination unavailable | warn | `path`, `error`, `retry_in_s` |
| cross-process coordination still unavailable | debug | `path`, `error` |
| cross-process coordination restored | info | `path` |
| cross-process coordination already uses another file for this host | warn | `path`, `ignored` |
| the system clock was set back: a slot further than one interval ahead is ignored | info | `path` |
| a deferral beyond one hour is capped | warn | `requested_s`, `applied_s` |

Each refusal emits exactly one warning. `throttle.paused` means that the
interval did not change: the requests in `scope` wait for `pause_ms`, for
example because the whole server is busy. `throttle.slowdown` means that
the interval was widened, and `throttle.saturated` that only probes are
sent. `retry_after_ms` is absent when the server sent no `Retry-After`.

`throttle.summary` counts the refusals received and the refused requests
sent again. It comes with the first response received at least two minutes
after the first refusal it counts, and `window_s` is the time since that
refusal. There is no timer: an application that stops sending requests gets
no summary for its last refusals.

To diagnose a slow call in an application with a tracing subscriber, enable
`musicbrainz_api::pipeline=debug,musicbrainz_api::throttle=debug`. Group
`pipeline.step` events by the process-local `call` number. Each reports the
previous operation (`wait`, `http` or `transport_error`), its `elapsed_ms`
and the next action (`slot`, `retry_or_contention`, `send` or `done`).
The initial wait covers setup. `pipeline.response` records the status.
These events omit URLs, credentials and bodies. Endpoint parsing happens
after the last step.

## Stress tests

From the repository root, `cargo xtask stress simulate --all` runs offline
with virtual time. `cargo xtask stress local --transport all` runs both HTTP
clients against a loopback server. See the [campaign guide](https://github.com/tagwire/musicbrainz-api/blob/v0.5.10/xtask/STRESS.md)
for comparisons, reports, limitations and the explicit live mode.

## Minimum Supported Rust Version

Rust **1.85**. The MSRV never increases in a patch release (`x.y.Z`); it may
increase in a minor release, with a note in the changelog. At least the last
six stable Rust releases are supported. CI checks the MSRV on every pull
request.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.

Data returned by MusicBrainz is subject to the
[MusicBrainz data licenses](https://musicbrainz.org/doc/About/Data_License),
not to the license of this crate.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in the work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions. See [CONTRIBUTING.md](CONTRIBUTING.md) and, for security issues,
[SECURITY.md](SECURITY.md).
