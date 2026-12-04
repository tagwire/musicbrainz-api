//! Live token renewal against `test.musicbrainz.org` and
//! `test.metabrainz.org`, never the main servers. Ignored by default.
//!
//! It needs the tokens of a test account, signed in once to an application
//! registered on `test.metabrainz.org` or `test.musicbrainz.org` (scope
//! `tag`), in a JSON file whose path is in `MB_TEST_OAUTH_FILE`. `cargo
//! xtask oauth-login` writes it:
//!
//! ```text
//! {"client_id": "…", "client_secret": "…",
//!  "access_token": "…", "refresh_token": "…"}
//! ```
//!
//! ```text
//! MB_TEST_OAUTH_FILE=.env.oauth.json \
//!   cargo test --all-features --test oauth_live -- --ignored --nocapture
//! ```
//!
//! Name the file `.env.<something>` so that git ignores it. **The test
//! rewrites it** with the new tokens: refresh tokens rotate, and the old one
//! is useless afterwards (presenting it again revokes every token of the
//! account for the application).
#![cfg(all(feature = "oauth", feature = "ureq"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "tests"
)]

#[path = "../xtask/src/project.rs"]
mod project;
#[path = "support/token_file.rs"]
mod token_file;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use musicbrainz_api::prelude::*;

#[test]
#[ignore = "live: test.musicbrainz.org, needs MB_TEST_OAUTH_FILE"]
fn an_expired_token_is_renewed_and_works() {
    let Some(path) = token_file::path() else {
        println!("MB_TEST_OAUTH_FILE not set: skipped");
        return;
    };
    let renewals = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&renewals);
    // Pretend it expired: the first request renews it.
    let token = token_file::load(&path, true, move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    let client = BlockingClient::builder()
        .user_agent(project::user_agent())
        .base_url(BaseUrl::parse("https://test.musicbrainz.org").unwrap())
        .refreshing_token(token.clone())
        .build()
        .unwrap();

    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let artist = client
        .lookup(nirvana)
        .with(ArtistInc::UserTags)
        .send()
        .unwrap();
    assert!(artist.user_tags.is_some());
    assert_eq!(renewals.load(Ordering::SeqCst), 1);
    let expires = token
        .tokens()
        .expires_at
        .expect("expires_in in the response");
    println!(
        "renewed; the new access token expires in {} s",
        token_file::seconds_left(expires)
    );

    // The new token is used as is.
    client
        .lookup(nirvana)
        .with(ArtistInc::UserTags)
        .send()
        .unwrap();
    assert_eq!(renewals.load(Ordering::SeqCst), 1);
}
