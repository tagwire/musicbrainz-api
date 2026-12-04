//! Live submission tests against `test.musicbrainz.org`, never the main
//! server. Ignored by default; they need the tokens of a test account with
//! the scopes `tag`, `rating` and `collection` (`musicbrainz:` prefixed on
//! MetaBrainz): either the token file written by `cargo xtask oauth-login`
//! (renewed as needed), or a bare access token in `MB_TEST_TOKEN`:
//!
//! ```text
//! MB_TEST_OAUTH_FILE=.env.oauth.json \
//! MB_TEST_COLLECTION=<MBID of a release collection of the test account> \
//!   cargo test --all-features --test submit_live -- --ignored --nocapture --test-threads 1
//! ```
//!
//! Each test puts the data back as it was.
//! `MB_TEST_COLLECTION` is optional: without it, the collection test is
//! skipped.
#![cfg(feature = "submit")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "tests"
)]

#[path = "../xtask/src/project.rs"]
mod project;
#[cfg(feature = "oauth")]
#[path = "support/token_file.rs"]
mod token_file;

use musicbrainz_api::model::{Collection, Release};
use musicbrainz_api::prelude::*;
use musicbrainz_api::query::ReleaseInc;
use musicbrainz_api::submit::{Ratings, TagVotes};

/// Nirvana, present on the test server (a copy of the main database).
const ARTIST: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
/// A release of Nevermind, present on the test server.
const RELEASE: &str = "b52a8f31-b5ab-34e9-92f4-f5b7110220f0";
/// A tag nobody else is likely to vote for.
const TAG: &str = "musicbrainz-api live test";

fn client() -> Option<musicbrainz_api_ureq::BlockingClient> {
    let builder = musicbrainz_api_ureq::builder()
        .user_agent(project::user_agent())
        .base_url(BaseUrl::parse("https://test.musicbrainz.org").unwrap());
    #[cfg(feature = "oauth")]
    if let Some(path) = token_file::path() {
        let token = token_file::load(&path, false, || println!("token renewed and saved"));
        return Some(builder.refreshing_token(token).build().unwrap());
    }
    let Ok(token) = std::env::var("MB_TEST_TOKEN") else {
        println!("neither MB_TEST_OAUTH_FILE nor MB_TEST_TOKEN set: skipped");
        return None;
    };
    Some(
        builder
            .oauth_token(SecretString::new(token))
            .build()
            .unwrap(),
    )
}

fn my_tags(c: &musicbrainz_api_ureq::BlockingClient, id: Mbid<Artist>) -> Vec<String> {
    let artist = c.lookup(id).with(ArtistInc::UserTags).send().unwrap();
    artist
        .user_tags
        .unwrap_or_default()
        .into_iter()
        .map(|t| t.name)
        .collect()
}

#[test]
#[ignore = "live: test.musicbrainz.org, needs MB_TEST_TOKEN"]
fn tag_vote_then_withdraw() {
    let Some(c) = client() else { return };
    let id: Mbid<Artist> = ARTIST.parse().unwrap();
    c.submit(&TagVotes::new().upvote(id, [TAG])).unwrap();
    assert!(my_tags(&c, id).iter().any(|t| t == TAG));
    c.submit(&TagVotes::new().withdraw(id, [TAG])).unwrap();
    assert!(!my_tags(&c, id).iter().any(|t| t == TAG));
}

#[test]
#[ignore = "live: test.musicbrainz.org, needs MB_TEST_TOKEN"]
fn rating_then_removal() {
    let Some(c) = client() else { return };
    let id: Mbid<Artist> = ARTIST.parse().unwrap();
    let before = c
        .lookup(id)
        .with(ArtistInc::UserRatings)
        .send()
        .unwrap()
        .user_rating
        .and_then(|r| r.value);
    c.submit(&Ratings::new().rate(id, 60)).unwrap();
    let rated = c.lookup(id).with(ArtistInc::UserRatings).send().unwrap();
    assert_eq!(rated.user_rating.and_then(|r| r.value), Some(60));
    // Back to the earlier rating, or none.
    c.submit(&Ratings::new().rate(id, before.unwrap_or(0)))
        .unwrap();
}

#[test]
#[ignore = "live: test.musicbrainz.org, needs MB_TEST_TOKEN and MB_TEST_COLLECTION"]
fn collection_add_then_remove() {
    let Some(c) = client() else { return };
    let Ok(collection) = std::env::var("MB_TEST_COLLECTION") else {
        println!("MB_TEST_COLLECTION not set: skipped");
        return;
    };
    let collection: Mbid<Collection> = collection.parse().unwrap();
    let release: Mbid<Release> = RELEASE.parse().unwrap();
    let held = |c: &musicbrainz_api_ureq::BlockingClient| {
        c.lookup(release)
            .with(ReleaseInc::UserCollections)
            .send()
            .unwrap()
            .collections
            .unwrap_or_default()
            .iter()
            .any(|k| k.id == collection)
    };
    let was_held = held(&c);
    let added = c.add_to_collection(collection, &[release]).unwrap();
    assert!(added.is_complete(), "{added:?}");
    assert!(held(&c));
    if !was_held {
        let removed = c.remove_from_collection(collection, &[release]).unwrap();
        assert!(removed.is_complete(), "{removed:?}");
        assert!(!held(&c));
    }
}
