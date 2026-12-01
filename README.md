# musicbrainz-api

Unofficial Rust client for the [MusicBrainz](https://musicbrainz.org) web
service (WS/2). Not affiliated with the MetaBrainz Foundation.

> **Status: early prototype (phase 0).** Only artist lookups are available.
> The API will change before 0.1.

## Why another client

- **Reliable rate limiting.** MusicBrainz allows about one request per second
  *per IP*, and answers every request of an IP with `503` beyond that. This
  crate shares one limiter per host across the whole process (every client,
  blocking or async, every clone, every thread), spaces requests by 1.1 s
  without bursts, routes retries through the limiter, and slows down
  automatically when the server answers `503`.
- **I/O-free core.** Request building, retries, rate limiting and parsing are
  pure code, tested with a simulated clock. Transports only send, receive and
  sleep: `ureq` (blocking, default), `reqwest` (async, tokio), or your own.
- **Types that prevent mistakes.** `Mbid<Artist>` is not an `Mbid<Release>`,
  includes are typed per entity, and a client cannot be built without a
  User-Agent.
- **Tolerant models.** An unknown value from the API never fails a response.

## Example

```rust,no_run
use musicbrainz_api::prelude::*;

fn main() -> Result<(), musicbrainz_api::Error> {
    let client = BlockingClient::builder()
        .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
        .build()?;

    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    let artist = client.lookup(nirvana).with(ArtistInc::Aliases).send()?;
    println!("{} ({:?})", artist.name, artist.country);
    Ok(())
}
```

A shorter name is one line away: `use musicbrainz_api as mb;`.

## If you keep receiving 503

MusicBrainz limits each **IP address**, not each program. When the server
keeps refusing requests even at the slowest rate, this crate concludes that
the cause is external, sends only spaced probe requests until the refusals
stop, and reports `Error::RateLimited { saturated: true, .. }`. Look for other
software querying MusicBrainz on your network (Picard, beets, Lidarr, media
servers…), an IPv4 address shared by your Internet provider, or a general
overload of musicbrainz.org.

## Features

| Feature | Default | Effect |
|---|:-:|---|
| `blocking` | ✅ | `BlockingClient` and the `BlockingTransport` trait |
| `ureq` | ✅ | Blocking transport based on `ureq` (rustls) |
| `async` | | Async `Client` and the `AsyncTransport` trait, without implementation |
| `reqwest` | | Async transport based on `reqwest` (rustls); requires tokio |
| `tracing` | | Rate-limiter events; never tokens nor bodies |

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
