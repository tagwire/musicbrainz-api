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
    clippy::print_stdout,
    reason = "tests"
)]

#[path = "../xtask/src/project.rs"]
mod project;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
use musicbrainz_api::prelude::*;

#[derive(serde::Deserialize, serde::Serialize)]
struct Stored {
    client_id: String,
    client_secret: String,
    access_token: String,
    refresh_token: String,
}

#[test]
#[ignore = "live: test.musicbrainz.org, needs MB_TEST_OAUTH_FILE"]
fn an_expired_token_is_renewed_and_works() {
    let Ok(path) = std::env::var("MB_TEST_OAUTH_FILE") else {
        println!("MB_TEST_OAUTH_FILE not set: skipped");
        return;
    };
    let path = PathBuf::from(path);
    let stored: Stored =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("token file")).unwrap();
    let renewals = Arc::new(Mutex::new(0_u32));

    let file = path.clone();
    let count = Arc::clone(&renewals);
    let (client_id, client_secret) = (stored.client_id.clone(), stored.client_secret.clone());
    let token = RefreshingToken::new(
        stored.client_id,
        SecretString::new(stored.client_secret),
        // Pretend it expired: the first request renews it.
        OAuthTokens::new(
            SecretString::new(stored.access_token),
            SecretString::new(stored.refresh_token),
        )
        .with_expiry(SystemTime::UNIX_EPOCH),
        move |new: &OAuthTokens| {
            let rewritten = Stored {
                client_id: client_id.clone(),
                client_secret: client_secret.clone(),
                access_token: new.access_token.expose().to_owned(),
                refresh_token: new.refresh_token.expose().to_owned(),
            };
            std::fs::write(&file, serde_json::to_string_pretty(&rewritten).unwrap())
                .expect("the new tokens must be saved");
            *count.lock().unwrap() += 1;
        },
    );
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
    assert_eq!(*renewals.lock().unwrap(), 1);
    let expires = token
        .tokens()
        .expires_at
        .expect("expires_in in the response");
    println!(
        "renewed; the new access token expires in {} s",
        expires
            .duration_since(SystemTime::now())
            .unwrap_or_default()
            .as_secs()
    );

    // The new token is used as is.
    client
        .lookup(nirvana)
        .with(ArtistInc::UserTags)
        .send()
        .unwrap();
    assert_eq!(*renewals.lock().unwrap(), 1);
}
