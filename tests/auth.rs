//! Authenticated requests: token source, single retry after a `401`.
#![cfg(feature = "ureq")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests"
)]

use std::collections::VecDeque;
use std::sync::Mutex;

use musicbrainz_api::auth::{TokenError, TokenSource};
use musicbrainz_api::config::Throttle;
use musicbrainz_api::ids::EditorName;
use musicbrainz_api::prelude::*;
use musicbrainz_api::transport::{BlockingTransport, HttpRequest, RawResponse, TransportError};

const EMPTY_PAGE: &str = r#"{"collection-count":0,"collection-offset":0,"collections":[]}"#;

/// Replies from a script and records the `Authorization` headers sent.
#[derive(Default)]
struct Scripted {
    replies: Mutex<VecDeque<u16>>,
    seen: Mutex<Vec<Option<String>>>,
}

impl BlockingTransport for &'static Scripted {
    fn send(
        &self,
        req: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> Result<RawResponse, TransportError> {
        self.seen
            .lock()
            .unwrap()
            .push(req.header("authorization").map(str::to_owned));
        let status = self
            .replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("script exhausted");
        let headers = [("content-type", "application/json")].into_iter().collect();
        Ok(RawResponse::new(status, headers, EMPTY_PAGE.into()))
    }
}

/// An application-managed token, renewed when the server rejects it.
struct Renewing(Mutex<u32>);

impl TokenSource for Renewing {
    fn token(&self) -> Result<SecretString, TokenError> {
        Ok(SecretString::new(format!(
            "token-{}",
            self.0.lock().unwrap()
        )))
    }

    fn rejected(&self, _: &SecretString) -> bool {
        *self.0.lock().unwrap() += 1;
        true
    }
}

fn transport(replies: &[u16]) -> &'static Scripted {
    let t: &'static Scripted = Box::leak(Box::default());
    t.replies.lock().unwrap().extend(replies);
    t
}

fn builder() -> musicbrainz_api::ClientBuilder<
    musicbrainz_api::Blocking,
    musicbrainz_api::DefaultTransport,
    musicbrainz_api::HasUserAgent,
> {
    BlockingClient::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse("https://mb.example").unwrap())
        .throttle(Throttle::isolated())
}

fn editor() -> EditorName {
    "Some Editor".parse().unwrap()
}

#[test]
fn a_rejected_token_is_renewed_once() {
    let t = transport(&[401, 200]);
    let c = builder()
        .token_source(Renewing(Mutex::new(1)))
        .transport(t)
        .build()
        .unwrap();
    let page = c
        .collections_of(&editor())
        .include_private()
        .send()
        .unwrap();
    assert_eq!(page.items.len(), 0);
    assert_eq!(
        *t.seen.lock().unwrap(),
        [
            Some("Bearer token-1".to_owned()),
            Some("Bearer token-2".to_owned())
        ]
    );
}

#[test]
fn a_fixed_token_is_not_retried_and_public_requests_carry_none() {
    let t = transport(&[200, 401]);
    let c = builder()
        .oauth_token(SecretString::new("fixed"))
        .transport(t)
        .build()
        .unwrap();
    c.collections_of(&editor()).send().unwrap();
    let err = c
        .collections_of(&editor())
        .include_private()
        .send()
        .unwrap_err();
    assert!(matches!(err, Error::Unauthorized), "{err:?}");
    assert_eq!(
        *t.seen.lock().unwrap(),
        [None, Some("Bearer fixed".to_owned())]
    );
}

#[test]
fn without_a_token_nothing_is_sent() {
    let t = transport(&[]);
    let c = builder().transport(t).build().unwrap();
    let err = c
        .collections_of(&editor())
        .include_private()
        .send()
        .unwrap_err();
    assert!(matches!(err, Error::Config(_)), "{err:?}");
    assert!(t.seen.lock().unwrap().is_empty());
}
