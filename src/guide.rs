//! Recipes for common tasks.
//!
//! Each recipe is a complete program; the examples are compiled with the
//! crate's tests, so they follow the API. They use the blocking client; the
//! async [`Client`](crate::Client) has the same methods, with `.await`.
//!
//! - [`artist_catalog`]: every release group, release and recording of an
//!   artist, without missing any.
//! - [`tag_from_disc_id`]: from a CD's disc ID (or its table of contents)
//!   to the titles and artists of its tracks.
//! - [`rate_in_services`]: respecting the rate limit in a multi-threaded
//!   service, or across several processes.

pub mod artist_catalog {
    //! # The whole catalogue of an artist
    //!
    //! A lookup returns at most 25 linked entities per include:
    //! `client.lookup(artist).with(ArtistInc::Releases)` silently stops at
    //! 25 releases. To get everything, **browse**: the client fetches page
    //! after page (100 items per request) at the allowed rate.
    //!
    //! ```no_run
    //! # #[cfg(feature = "ureq")]
    //! # fn main() -> Result<(), musicbrainz_api::Error> {
    //! use musicbrainz_api::model::{Recording, Release, ReleaseGroup};
    //! use musicbrainz_api::prelude::*;
    //! use musicbrainz_api::query::ReleaseBrowseInc;
    //!
    //! let client = BlockingClient::builder()
    //!     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    //!     .build()?;
    //! let artist: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
    //!
    //! // Release groups: albums, singles, EPs… (filter with `.release_group_type(…)`).
    //! for group in client.browse::<ReleaseGroup>().by(artist).items() {
    //!     let group = group?;
    //!     println!("group   {} ({:?})", group.title, group.primary_type);
    //! }
    //!
    //! // Releases credited to the artist, with their release group.
    //! for release in client
    //!     .browse::<Release>()
    //!     .by(artist)
    //!     .with(ReleaseBrowseInc::ReleaseGroups)
    //!     .items()
    //! {
    //!     let release = release?;
    //!     println!("release {} {:?}", release.title, release.date);
    //! }
    //!
    //! // Recordings credited to the artist.
    //! for recording in client.browse::<Recording>().by(artist).items() {
    //!     println!("track   {}", recording?.title);
    //! }
    //! # Ok(())
    //! # }
    //! # #[cfg(not(feature = "ureq"))]
    //! # fn main() {}
    //! ```
    //!
    //! Things to know:
    //!
    //! - `browse::<Release>().by(artist)` returns the releases credited to
    //!   the artist. Compilations where the artist only appears on some
    //!   tracks come from `browse::<Release>().by_track_artist(artist)`.
    //! - A large catalogue takes time: at one request per 1.1 s, 3,000
    //!   releases need about 30 requests, so roughly 35 s. Each page counts
    //!   as one request; an include does not add requests.
    //! - `items()` yields one `Result` per item. After an error, the
    //!   iteration stops; the items already received are kept.
    //! - `pages()` gives whole pages, with the total `count`, to show
    //!   progress.
}

pub mod tag_from_disc_id {
    //! # Tagging a CD from its disc ID
    //!
    //! A ripper computes the disc ID (and the table of contents) from the
    //! CD; this crate does not read the drive. A disc ID lookup then gives
    //! the releases that hold the disc, with their tracks.
    //!
    //! ```no_run
    //! # #[cfg(feature = "ureq")]
    //! # fn main() -> Result<(), musicbrainz_api::Error> {
    //! use musicbrainz_api::ids::{DiscId, Toc};
    //! use musicbrainz_api::model::{Release, credit_string};
    //! use musicbrainz_api::prelude::*;
    //! use musicbrainz_api::query::{DiscIdResult, ReleaseInc};
    //!
    //! let client = BlockingClient::builder()
    //!     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
    //!     .build()?;
    //!
    //! let disc_id: DiscId = "lwHl8fGzJyLXQR33ug60E8jhf4k-".parse()?;
    //! let toc: Toc = "1 12 267257 150 22767 41887 58317 72102 91375 104652 115380 132165 143932 159870 174597"
    //!     .parse()?;
    //!
    //! // With `.toc(…)`, an unknown disc ID falls back to a fuzzy match on
    //! // the track layout instead of a 404.
    //! let found = client
    //!     .by_disc_id(disc_id)
    //!     .toc(toc)
    //!     .with(ReleaseInc::Recordings)
    //!     .with(ReleaseInc::ArtistCredits)
    //!     .send()?;
    //!
    //! let releases: Vec<Release> = match found {
    //!     DiscIdResult::Disc(disc) => disc.releases.unwrap_or_default(),
    //!     DiscIdResult::Fuzzy(releases) => releases,
    //!     DiscIdResult::CdStub(stub) => {
    //!         println!("only a CD stub: {}", stub.title);
    //!         return Ok(());
    //!     }
    //!     _ => {
    //!         println!("unknown disc: ask the user to submit it");
    //!         return Ok(());
    //!     }
    //! };
    //!
    //! // Several releases can hold the same disc (reissues, countries): let
    //! // the user choose. Here, the first one.
    //! if let Some(release) = releases.first() {
    //!     println!("{} ({:?})", release.title, release.country);
    //!     for medium in release.media.iter().flatten() {
    //!         for track in medium.tracks.iter().flatten() {
    //!             let artist = track.artist_credit.as_deref().map(credit_string);
    //!             println!("{:>3} {} / {}", track.number, track.title, artist.unwrap_or_default());
    //!         }
    //!     }
    //! }
    //! # Ok(())
    //! # }
    //! # #[cfg(not(feature = "ureq"))]
    //! # fn main() {}
    //! ```
    //!
    //! Things to know:
    //!
    //! - A release can have several media: the disc matches **one** of them,
    //!   the one whose `discs` contains the disc ID.
    //! - Tracks need `ReleaseInc::Recordings`; without it, media come
    //!   without their tracks.
    //! - Without a disc ID, `client.by_toc(toc)` does the fuzzy match alone.
    //!   `.all_media_formats()` extends it beyond CDs.
    //! - The MBIDs to write into the file's tags are `release.id`,
    //!   `track.id` and, from the recording, `recording.id`.
}

pub mod rate_in_services {
    //! # Respecting the rate limit in a multi-threaded service
    //!
    //! MusicBrainz allows about one request per second **per IP address**.
    //! The crate keeps one limiter per host for the whole process: every
    //! client, blocking or async, on any thread, takes its turn in the same
    //! queue, in arrival order. There is nothing to add for threads: clone
    //! the client (a cheap handle) or share it.
    //!
    //! ```no_run
    //! # #[cfg(feature = "ureq")]
    //! # fn main() -> Result<(), musicbrainz_api::Error> {
    //! use std::time::Duration;
    //!
    //! use musicbrainz_api::prelude::*;
    //!
    //! let client = BlockingClient::builder()
    //!     .user_agent(UserAgent::new("MyService", "2.0.0", Contact::url("https://example.org"))?)
    //!     // Called on every rate-limit refusal: feed your metrics or logs.
    //!     .on_rate_limited(|info| eprintln!("rate limited: {info:?}"))
    //!     .build()?;
    //!
    //! let ids: Vec<Mbid<Artist>> = vec![
    //!     "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?,
    //!     "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d".parse()?,
    //! ];
    //! std::thread::scope(|scope| {
    //!     for id in &ids {
    //!         let client = client.clone();
    //!         scope.spawn(move || {
    //!             // A request answered within 10 s, or an error: never longer.
    //!             match client.with_deadline(Duration::from_secs(10)).lookup(*id).send() {
    //!                 Ok(artist) => println!("{}", artist.name),
    //!                 Err(Error::RateLimited { saturated: true, .. }) => {
    //!                     println!("MusicBrainz refuses this IP for now: answer 503 upstream");
    //!                 }
    //!                 Err(e) => println!("{id}: {e}"),
    //!             }
    //!         });
    //!     }
    //! });
    //!
    //! if let Some(stats) = client.throttle_stats() {
    //!     println!("{} waiting, interval {:?}, mode {:?}", stats.queued, stats.interval, stats.mode);
    //! }
    //! # Ok(())
    //! # }
    //! # #[cfg(not(feature = "ureq"))]
    //! # fn main() {}
    //! ```
    //!
    //! Things to know:
    //!
    //! - **More threads do not mean more requests.** Ten threads get one
    //!   request per 1.1 s between them; the others wait their turn. Size
    //!   your queue, not your thread pool.
    //! - **Bound the wait.** Every request has a deadline (120 s by
    //!   default, [`ClientBuilder::deadline`](crate::ClientBuilder::deadline)).
    //!   For a request served to a user, use `with_deadline`: when the next
    //!   slot comes too late, the request fails at once
    //!   ([`RateLimitCause::NoSlotBeforeDeadline`](crate::RateLimitCause::NoSlotBeforeDeadline))
    //!   instead of holding the caller.
    //! - **`503` responses slow the whole process down** (the limiter widens
    //!   its interval, then comes back to 1.1 s). Retries go through the
    //!   limiter too: do not add a back-off of your own.
    //! - **`saturated: true`** means MusicBrainz keeps refusing: the limiter
    //!   only sends spaced probes until it answers again. Report it as a
    //!   temporary unavailability.
    //! - **Several processes on one machine** (workers, cron jobs) share
    //!   the IP but not the limiter. With the `cross-process` feature,
    //!   `ClientBuilder::coordinate_across_processes()` makes them share
    //!   one rate through a locked file in a local directory (not a network
    //!   file system).
    //! - **Several machines behind one IP** cannot coordinate through this
    //!   crate: give each one a longer interval with
    //!   [`Throttle::shared().interval(…)`](crate::config::Throttle::interval)
    //!   so that their sum stays under one request per second.
}
