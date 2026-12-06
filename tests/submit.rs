//! Submissions through a client, against a scripted server: what is sent,
//! and how a collection change split into several requests reports back.
#![cfg(feature = "submit")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "tests"
)]

use std::collections::VecDeque;
use std::sync::Mutex;

use musicbrainz_api::Error;
use musicbrainz_api::config::Throttle;
use musicbrainz_api::model::{Collection, Release};
use musicbrainz_api::prelude::*;
use musicbrainz_api::submit::{Ratings, TagVotes};
use musicbrainz_api::transport::{
    BlockingTransport, HttpRequest, Method, RawResponse, TransportError,
};

/// Replies with the scripted statuses and records each request.
#[derive(Default)]
struct Scripted {
    replies: Mutex<VecDeque<(u16, &'static str)>>,
    seen: Mutex<Vec<(Method, String, Option<String>)>>,
}

impl BlockingTransport for &'static Scripted {
    fn send(
        &self,
        req: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> Result<RawResponse, TransportError> {
        let body = req
            .body
            .as_ref()
            .map(|b| String::from_utf8(b.bytes.clone()).unwrap());
        self.seen.lock().unwrap().push((req.method, req.url, body));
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

const OK: (u16, &str) = (200, r#"{"message":"OK"}"#);
const NOT_YOURS: (u16, &str) = (
    400,
    r#"{"error":"You do not have permission to modify this collection"}"#,
);

fn client(
    replies: &[(u16, &'static str)],
) -> (BlockingClient<&'static Scripted>, &'static Scripted) {
    let t: &'static Scripted = Box::leak(Box::default());
    t.replies.lock().unwrap().extend(replies);
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Tagger", "2.1", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse("https://mb.example").unwrap())
        .throttle(Throttle::isolated())
        .oauth_token(SecretString::new("t"))
        .transport(t)
        .build()
        .unwrap();
    (c, t)
}

fn nirvana() -> Mbid<Artist> {
    "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap()
}

#[test]
fn a_submission_is_one_post() {
    let (c, t) = client(&[OK, NOT_YOURS]);
    c.submit(&TagVotes::new().upvote(nirvana(), ["grunge"]))
        .unwrap();
    let err = c.submit(&Ratings::new().rate(nirvana(), 60)).unwrap_err();
    assert!(matches!(err, Error::Status { status: 400, .. }), "{err:?}");
    let seen = t.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert_eq!(seen[0].0, Method::Post);
    assert_eq!(
        seen[0].1,
        "https://mb.example/ws/2/tag?client=Tagger-2.1&fmt=json"
    );
    assert!(seen[0].2.as_ref().unwrap().contains("<name>grunge</name>"));
    assert_eq!(
        seen[1].1,
        "https://mb.example/ws/2/rating?client=Tagger-2.1&fmt=json"
    );
}

#[test]
fn a_long_collection_change_reports_each_request() {
    let (c, t) = client(&[NOT_YOURS, OK]);
    let collection: Mbid<Collection> = "f34c079d-374e-4436-9448-da92dedef3cd".parse().unwrap();
    let releases: Vec<Mbid<Release>> = (0..450u128)
        .map(|n| Mbid::from_uuid(uuid::Uuid::from_u128(n)))
        .collect();
    let outcome = c.add_to_collection(collection, &releases).unwrap();
    assert!(!outcome.is_complete());
    assert_eq!(outcome.succeeded, 50);
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].0, 0..400);
    assert!(matches!(
        outcome.failed[0].1,
        Error::Status { status: 400, .. }
    ));
    let seen = t.seen.lock().unwrap();
    assert_eq!(seen.len(), 2);
    assert!(
        seen.iter()
            .all(|(m, _, body)| *m == Method::Put && body.is_none())
    );
    assert!(seen[1].1.starts_with(
        "https://mb.example/ws/2/collection/f34c079d-374e-4436-9448-da92dedef3cd/releases/\
         00000000-0000-0000-0000-000000000190;"
    ));
}

#[test]
fn nothing_is_sent_without_a_token() {
    let t: &'static Scripted = Box::leak(Box::default());
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Tagger", "2.1", Contact::email("test@example.org")).unwrap())
        .throttle(Throttle::isolated())
        // Isolated from the other tests: needs the opt-in on musicbrainz.org.
        .i_have_permission_to_exceed_rate_limit()
        .transport(t)
        .build()
        .unwrap();
    let collection: Mbid<Collection> = "f34c079d-374e-4436-9448-da92dedef3cd".parse().unwrap();
    assert!(matches!(
        c.remove_from_collection(collection, &[nirvana()]),
        Err(Error::Config(_))
    ));
    assert!(matches!(
        c.submit(&TagVotes::new().upvote(nirvana(), ["grunge"])),
        Err(Error::Config(_))
    ));
    assert!(t.seen.lock().unwrap().is_empty());
}

/// The async methods give `Send` futures, usable in `tokio::spawn`.
#[allow(dead_code, reason = "compile-time check")]
fn async_submissions_are_send(c: &musicbrainz_api_reqwest::Client) {
    fn send<F: Send>(_: F) {}
    let collection: Mbid<Collection> = "f34c079d-374e-4436-9448-da92dedef3cd".parse().unwrap();
    send(c.submit(&Ratings::new().rate(nirvana(), 60)));
    send(c.add_to_collection(collection, &[nirvana()]));
}
