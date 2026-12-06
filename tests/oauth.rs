//! Token renewal through a client, against a scripted server.
#![cfg(feature = "oauth")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::collections::VecDeque;
use std::sync::Mutex;

use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
use musicbrainz_api::config::{ConfigError, Throttle};
use musicbrainz_api::prelude::*;
use musicbrainz_api::transport::{BlockingTransport, HttpRequest, RawResponse, TransportError};

/// Replies with the scripted responses and records each request.
#[derive(Default)]
struct Scripted {
    replies: Mutex<VecDeque<(u16, &'static str)>>,
    seen: Mutex<Vec<HttpRequest>>,
}

impl BlockingTransport for &'static Scripted {
    fn send(
        &self,
        req: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> Result<RawResponse, TransportError> {
        self.seen.lock().unwrap().push(req);
        let (status, body) = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("script exhausted");
        let headers = [("content-type", "application/json")].into_iter().collect();
        Ok(RawResponse::new(status, headers, body.into()))
    }
}

const ARTIST: &str = r#"{"id":"5b11f4ce-a62d-471e-81fc-a69a8278c7da","name":"Nirvana",
    "sort-name":"Nirvana","user-tags":[]}"#;

fn token(saved: &'static Mutex<Vec<OAuthTokens>>) -> RefreshingToken {
    RefreshingToken::new(
        "id",
        SecretString::new("secret"),
        OAuthTokens::new(SecretString::new("meba_a1"), SecretString::new("meba_r1")),
        |t: &OAuthTokens| saved.lock().unwrap().push(t.clone()),
    )
}

fn user_agent() -> UserAgent {
    UserAgent::new("Tagger", "2.1", Contact::email("test@example.org")).unwrap()
}

#[test]
fn a_rejected_token_is_renewed_on_the_metabrainz_test_server() {
    let saved: &'static Mutex<Vec<OAuthTokens>> = Box::leak(Box::default());
    let t: &'static Scripted = Box::leak(Box::default());
    t.replies.lock().unwrap().extend([
        (
            401,
            r#"{"error":"Your credentials could not be verified."}"#,
        ),
        (
            200,
            r#"{"access_token":"meba_a2","token_type":"Bearer","expires_in":3600,
                "refresh_token":"meba_r2","scope":"musicbrainz:tag"}"#,
        ),
        (200, ARTIST),
    ]);
    let client = musicbrainz_api_ureq::builder()
        .user_agent(user_agent())
        .base_url(BaseUrl::parse("https://test.musicbrainz.org").unwrap())
        .throttle(Throttle::isolated())
        // Isolated from the other tests: needs the opt-in on musicbrainz.org.
        .i_have_permission_to_exceed_rate_limit()
        .refreshing_token(token(saved))
        .transport(t)
        .build()
        .unwrap();
    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let artist = client.lookup(id).with(ArtistInc::UserTags).send().unwrap();
    assert_eq!(artist.name, "Nirvana");

    let seen = t.seen.lock().unwrap();
    assert_eq!(seen.len(), 3);
    assert_eq!(seen[0].header("authorization"), Some("Bearer meba_a1"));
    assert_eq!(seen[1].url, "https://test.metabrainz.org/oauth2/token");
    let form = String::from_utf8(seen[1].body.as_ref().unwrap().bytes.clone()).unwrap();
    assert!(form.contains("refresh_token=meba_r1"), "{form}");
    assert_eq!(seen[2].header("authorization"), Some("Bearer meba_a2"));
    let saved = saved.lock().unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].refresh_token.expose(), "meba_r2");
}

#[test]
fn a_refreshing_token_needs_an_endpoint_on_another_server() {
    let saved: &'static Mutex<Vec<OAuthTokens>> = Box::leak(Box::default());
    let mirror = BaseUrl::parse("https://mirror.example").unwrap();
    let err = musicbrainz_api_ureq::builder()
        .user_agent(user_agent())
        .base_url(mirror.clone())
        .refreshing_token(token(saved))
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        ConfigError::TokenUrlRequired {
            host: "mirror.example".to_owned()
        }
    );
    let explicit = token(saved)
        .token_url("https://auth.example/oauth2/token")
        .unwrap();
    assert!(
        musicbrainz_api_ureq::builder()
            .user_agent(user_agent())
            .base_url(mirror)
            .refreshing_token(explicit)
            .build()
            .is_ok()
    );
}

/// The async client accepts the same token, and its futures stay `Send`.
#[allow(dead_code, reason = "compile-time check")]
fn async_requests_with_a_refreshing_token_are_send(token: RefreshingToken) {
    fn send<F: Send>(_: F) {}
    let client = musicbrainz_api_reqwest::builder()
        .unwrap()
        .user_agent(user_agent())
        .refreshing_token(token)
        .build()
        .unwrap();
    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    send(async move { client.lookup(id).send().await });
}
