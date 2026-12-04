//! Auto traits the public API promises: clients, errors, requests and
//! results can be shared across threads. Losing one of them is a breaking
//! change; this test makes it a compile error.

#![allow(dead_code, clippy::unwrap_used, reason = "tests: compile-time checks")]

use musicbrainz_api::Error;
use musicbrainz_api::config::{RateLimitInfo, Throttle, ThrottleStats, UserAgent};
use musicbrainz_api::ids::{AnyMbid, Mbid};
use musicbrainz_api::model::{Artist, Recording, Release};
use musicbrainz_api::query::{Browse, Lookup, Page, Scored, Search};

fn shareable<T: Send + Sync + Unpin + 'static>() {}

#[test]
fn core_types_are_send_sync_unpin() {
    shareable::<Error>();
    shareable::<UserAgent>();
    shareable::<Throttle>();
    shareable::<ThrottleStats>();
    shareable::<RateLimitInfo>();
    shareable::<Mbid<Artist>>();
    shareable::<AnyMbid>();
    shareable::<Artist>();
    shareable::<Release>();
    shareable::<Lookup<Artist>>();
    shareable::<Browse<Release>>();
    shareable::<Search<Recording>>();
    shareable::<Page<Release>>();
    shareable::<Scored<Artist>>();
}

#[cfg(feature = "ureq")]
#[test]
fn blocking_client_is_send_sync() {
    shareable::<musicbrainz_api::BlockingClient>();
}

#[cfg(feature = "reqwest")]
#[test]
fn async_client_is_send_sync() {
    shareable::<musicbrainz_api::Client>();
}

fn spawnable<T: Send + 'static>(_: &T) {}

/// Audit ARC-003: pagination iterators and streams own their client: a
/// function can build the client and return them, and they can move to
/// another thread or task.
#[cfg(feature = "ureq")]
#[test]
fn blocking_iterators_own_their_client() {
    use musicbrainz_api::prelude::*;

    fn releases(artist: Mbid<Artist>) -> impl Iterator<Item = Result<Release, Error>> {
        let client = BlockingClient::builder()
            .user_agent(UserAgent::new("Test", "1", Contact::email("t@example.org")).unwrap())
            .build()
            .unwrap();
        client.browse::<Release>().by(artist).items()
    }
    let artist: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let items = releases(artist);
    spawnable(&items);
    std::thread::spawn(move || drop(items)).join().unwrap();
}

#[cfg(feature = "reqwest")]
#[test]
fn async_streams_own_their_client() {
    use musicbrainz_api::prelude::*;

    let client = Client::builder()
        .user_agent(UserAgent::new("Test", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap();
    let artist: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let items = client.browse::<Release>().by(artist).items();
    drop(client);
    spawnable(&items);
    let pages = client_free_pages(artist);
    spawnable(&pages);
}

#[cfg(feature = "reqwest")]
fn client_free_pages(
    artist: Mbid<Artist>,
) -> impl futures_core::Stream<Item = Result<Page<Release>, Error>> + Send + 'static {
    use musicbrainz_api::prelude::*;
    Client::builder()
        .user_agent(UserAgent::new("Test", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap()
        .browse::<Release>()
        .by(artist)
        .pages()
}
