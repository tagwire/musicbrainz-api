//! Blocking client + `ureq` transport against a local scripted server.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests"
)]

mod common;

use std::io::Write;
use std::time::{Duration, Instant};

use common::{ARTIST_JSON, Reply, Server};
use musicbrainz_api::config::Throttle;
use musicbrainz_api::prelude::*;

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

fn client(server: &Server, throttle: Throttle) -> musicbrainz_api_ureq::BlockingClient {
    musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(throttle)
        .retry(
            RetryPolicy::default()
                .with_backoff(Duration::from_millis(10), Duration::from_millis(50)),
        )
        .build()
        .unwrap()
}

fn nirvana() -> Mbid<Artist> {
    NIRVANA.parse().unwrap()
}

#[test]
fn lookup_builds_the_exact_request_and_decodes() {
    let server = Server::start(vec![Reply::json(200, ARTIST_JSON)]);
    let c = client(&server, Throttle::disabled());
    let artist = c
        .lookup(nirvana())
        .with(ArtistInc::Genres)
        .with(ArtistInc::Aliases)
        .send()
        .unwrap();
    assert_eq!(artist.name, "Nirvana");
    assert_eq!(artist.disambiguation, None);
    assert_eq!(artist.aliases, Some(vec![]));
    assert_eq!(artist.country.unwrap().as_str(), "US");
    assert_eq!(artist.life_span.unwrap().end.unwrap().year(), Some(1994));

    let req = &server.received()[0];
    assert_eq!(req.method, "GET");
    assert_eq!(
        req.target,
        format!("/ws/2/artist/{NIRVANA}?inc=aliases+genres&fmt=json")
    );
    assert_eq!(req.header("accept"), Some("application/json"));
    assert!(
        req.header("user-agent")
            .unwrap()
            .starts_with("Test/1.0 ( test@example.org ) musicbrainz-api/")
    );
    assert_eq!(req.header("authorization"), None);
}

#[test]
fn status_errors_are_mapped() {
    let server = Server::start(vec![
        Reply::json(404, r#"{"error":"Not Found"}"#),
        Reply::json(400, r#"{"error":"Invalid inc","help":"doc"}"#),
    ]);
    let c = client(&server, Throttle::disabled());
    assert!(c.lookup(nirvana()).send().unwrap_err().is_not_found());
    match c.lookup(nirvana()).send().unwrap_err() {
        Error::Status {
            status: 400,
            message,
            ..
        } => assert_eq!(message.as_deref(), Some("Invalid inc")),
        other => unreachable!("{other:?}"),
    }
}

#[test]
fn retries_503_then_succeeds() {
    let server = Server::start(vec![
        Reply::new(503).header("Retry-After", "0"),
        Reply::json(200, ARTIST_JSON),
    ]);
    let c = client(
        &server,
        Throttle::isolated().with_interval(Duration::from_millis(50)),
    );
    assert_eq!(c.lookup(nirvana()).send().unwrap().name, "Nirvana");
    assert_eq!(server.received().len(), 2);
    let stats = c.throttle_stats().unwrap();
    assert_eq!(stats.rate_limited_total, 1);
}

#[test]
fn body_limit_stops_reading() {
    let big = format!("{{\"pad\":\"{}\"}}", "x".repeat(10_000));
    let server = Server::start(vec![Reply::json(200, &big)]);
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .max_body(1_000)
        .build()
        .unwrap();
    assert!(matches!(
        c.lookup(nirvana()).send(),
        Err(Error::BodyTooLarge { limit: 1_000, .. })
    ));
}

#[test]
fn timeout_is_a_transport_error() {
    let server = Server::start(vec![
        Reply::json(200, ARTIST_JSON).delay(Duration::from_secs(2)),
    ]);
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .timeouts(Timeouts::default().with_total(Duration::from_millis(300)))
        .retry(RetryPolicy::default().with_max_attempts(1))
        .build()
        .unwrap();
    let start = Instant::now();
    let err = c.lookup(nirvana()).send().unwrap_err();
    assert!(matches!(err, Error::Transport(_)), "{err:?}");
    assert!(err.is_retryable());
    assert!(start.elapsed() < Duration::from_millis(1500));
}

#[test]
fn redirects_are_followed_by_the_core() {
    let server = Server::start(vec![
        Reply::new(302).header(
            "Location",
            &format!("/ws/2/artist/{NIRVANA}?fmt=json&moved=1"),
        ),
        Reply::json(200, ARTIST_JSON),
    ]);
    let c = client(&server, Throttle::disabled());
    assert_eq!(c.lookup(nirvana()).send().unwrap().name, "Nirvana");
    assert!(server.received()[1].target.ends_with("moved=1"));
}

#[test]
fn gzip_bodies_are_decompressed() {
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    enc.write_all(ARTIST_JSON.as_bytes()).unwrap();
    let gz = enc.finish().unwrap();
    let server = Server::start(vec![
        Reply::new(200)
            .header("Content-Type", "application/json")
            .header("Content-Encoding", "gzip")
            .body(gz),
    ]);
    let c = client(&server, Throttle::disabled());
    assert_eq!(c.lookup(nirvana()).send().unwrap().name, "Nirvana");
    assert!(
        server.received()[0]
            .header("accept-encoding")
            .unwrap_or_default()
            .contains("gzip")
    );
}

/// The limit applies to the decompressed body: a small gzip body that
/// inflates past it is refused (decompression bomb).
#[test]
fn the_body_limit_applies_after_decompression() {
    let json = format!("{{\"pad\":\"{}\"}}", "x".repeat(1 << 20));
    let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(json.as_bytes()).unwrap();
    let gz = enc.finish().unwrap();
    assert!(gz.len() < 10_000, "{}", gz.len());
    let server = Server::start(vec![
        Reply::new(200)
            .header("Content-Type", "application/json")
            .header("Content-Encoding", "gzip")
            .body(gz),
    ]);
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .max_body(10_000)
        .build()
        .unwrap();
    assert!(matches!(
        c.lookup(nirvana()).send(),
        Err(Error::BodyTooLarge { limit: 10_000, .. })
    ));
}

/// Two independent clients of the same host share one limiter.
#[test]
fn clients_of_the_same_host_share_the_limiter() {
    let replies = (0..4).map(|_| Reply::json(200, ARTIST_JSON)).collect();
    let server = Server::start(replies);
    let interval = Duration::from_millis(250);
    let a = client(&server, Throttle::shared().with_interval(interval));
    let b = client(&server, Throttle::shared().with_interval(interval));
    let start = Instant::now();
    let handles: Vec<_> = [a.clone(), b.clone(), a, b]
        .into_iter()
        .map(|c| std::thread::spawn(move || c.lookup(nirvana()).send().map(|_| Instant::now())))
        .collect();
    let mut done: Vec<_> = handles
        .into_iter()
        .map(|h| h.join().unwrap().unwrap())
        .collect();
    done.sort_unstable();
    // 4 requests, 1 immediate slot then 3 intervals.
    assert!(start.elapsed() >= interval * 3, "{:?}", start.elapsed());
}

#[test]
fn configuration_is_validated() {
    let ua = || UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap();
    let err = musicbrainz_api_ureq::builder()
        .user_agent(ua())
        .throttle(Throttle::disabled())
        .build()
        .unwrap_err();
    assert_eq!(
        err,
        musicbrainz_api::config::ConfigError::RateLimitOptInRequired
    );
    let err = musicbrainz_api_ureq::builder()
        .user_agent(ua())
        .base_url(BaseUrl::parse("http://localhost:1").unwrap())
        .build()
        .unwrap_err();
    assert_eq!(err, musicbrainz_api::config::ConfigError::InsecureHttp);
}

/// Pages advance by the number of items received (500-track cap), and
/// iterators use pages of 100.
#[test]
fn items_walk_every_page() {
    let server = Server::start(vec![
        Reply::json(200, &common::release_page(5, 0, 2)),
        Reply::json(200, &common::release_page(5, 2, 2)),
        Reply::json(200, &common::release_page(5, 4, 1)),
    ]);
    let c = client(&server, Throttle::disabled());
    let items: Vec<_> = c
        .browse::<musicbrainz_api::model::Release>()
        .by(nirvana())
        .items()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(items.len(), 5);
    let targets: Vec<_> = server.received().iter().map(|r| r.target.clone()).collect();
    let base = format!("/ws/2/release?artist={NIRVANA}&limit=100");
    assert_eq!(
        targets,
        [
            format!("{base}&fmt=json"),
            format!("{base}&offset=2&fmt=json"),
            format!("{base}&offset=4&fmt=json"),
        ]
    );
}

#[test]
fn pages_stop_after_the_first_error() {
    let server = Server::start(vec![
        Reply::json(200, &common::release_page(5, 0, 2)),
        Reply::json(404, r#"{"error":"Not Found"}"#),
    ]);
    let c = client(&server, Throttle::disabled());
    let pages: Vec<_> = c
        .browse::<musicbrainz_api::model::Release>()
        .by(nirvana())
        .pages()
        .collect();
    assert_eq!(pages.len(), 2);
    assert!(pages[0].is_ok());
    assert!(pages[1].as_ref().unwrap_err().is_not_found());
}

#[test]
fn search_items_walk_every_page_with_scores() {
    use musicbrainz_api::query::ArtistQuery;
    let page = |offset: u32, names: &[&str]| {
        let items: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                format!(
                    r#"{{"id": "00000000-0000-4000-8000-00000000000{i}", "name": "{n}", "sort-name": "{n}", "score": {}}}"#,
                    100 - i
                )
            })
            .collect();
        format!(
            r#"{{"created": "2026-12-01T20:12:15.867Z", "count": 3, "offset": {offset}, "artists": [{}]}}"#,
            items.join(",")
        )
    };
    let server = Server::start(vec![
        Reply::json(200, &page(0, &["A", "B"])),
        Reply::json(200, &page(2, &["C"])),
    ]);
    let c = client(&server, Throttle::disabled());
    let results: Vec<_> = c
        .search::<Artist>(
            ArtistQuery::new()
                .artist("x y")
                .country("US".parse().unwrap()),
        )
        .items()
        .collect::<Result<_, _>>()
        .unwrap();
    let names: Vec<_> = results.iter().map(|s| s.item.name.as_str()).collect();
    assert_eq!(names, ["A", "B", "C"]);
    let targets: Vec<_> = server.received().iter().map(|r| r.target.clone()).collect();
    assert_eq!(
        targets[0],
        "/ws/2/artist?query=artist:%22x%20y%22%20AND%20country:%22US%22&limit=100&fmt=json"
    );
    assert!(targets[1].contains("&offset=2&"));
}

/// `by_urls`: one request per 100 URLs, results joined; a single unknown
/// URL (404) gives an empty list.
#[test]
fn by_urls_splits_and_joins() {
    let url = |n: u32| {
        format!(r#"{{"id": "00000000-0000-4000-8000-{n:012}", "resource": "https://e.org/{n}"}}"#)
    };
    let list = |items: &[u32]| {
        let urls: Vec<_> = items.iter().map(|n| url(*n)).collect();
        format!(
            r#"{{"url-count": {}, "url-offset": 0, "urls": [{}]}}"#,
            items.len(),
            urls.join(",")
        )
    };
    let server = Server::start(vec![
        Reply::json(200, &list(&[1, 2])),
        Reply::json(200, &list(&[120])),
        Reply::json(404, r#"{"error": "Not Found"}"#),
    ]);
    let c = client(&server, Throttle::disabled());
    let inputs: Vec<String> = (0..150).map(|n| format!("https://e.org/{n}")).collect();
    let found = c.by_urls(&inputs).send().unwrap();
    let resources: Vec<_> = found.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(
        resources,
        ["https://e.org/1", "https://e.org/2", "https://e.org/120"]
    );
    let received = server.received();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0].target.matches("resource=").count(), 100);
    assert_eq!(received[1].target.matches("resource=").count(), 50);
    assert!(
        received[1]
            .target
            .contains("resource=https:%2F%2Fe.org%2F149")
    );

    let unknown = c.by_urls(["https://unknown.example/"]).send().unwrap();
    assert_eq!(unknown.len(), 0);
    // No URL: no request.
    assert_eq!(c.by_urls(Vec::<String>::new()).send().unwrap().len(), 0);
    assert_eq!(server.received().len(), 3);
}

/// `by_urls(…).send_partial()`: a failed request does not drop the URLs
/// found by the others, and tells which positions to ask again.
#[test]
fn by_urls_send_partial_keeps_what_was_found() {
    let list = |n: u32| {
        format!(
            r#"{{"url-count": 1, "url-offset": 0, "urls": [
                {{"id": "00000000-0000-4000-8000-{n:012}", "resource": "https://e.org/{n}"}}]}}"#
        )
    };
    let server = Server::start(vec![
        Reply::json(200, &list(1)),
        Reply::json(400, r#"{"error": "Invalid resource"}"#),
        Reply::json(200, &list(220)),
    ]);
    let c = client(&server, Throttle::disabled());
    let inputs: Vec<String> = (0..250).map(|n| format!("https://e.org/{n}")).collect();
    let outcome = c.by_urls(&inputs).send_partial();
    assert!(!outcome.is_complete());
    let resources: Vec<_> = outcome.urls.iter().map(|u| u.resource.as_str()).collect();
    assert_eq!(resources, ["https://e.org/1", "https://e.org/220"]);
    assert_eq!(outcome.failed.len(), 1);
    assert_eq!(outcome.failed[0].0, 100..200);
    assert_eq!(outcome.failed[0].1.status(), Some(400));
    assert_eq!(server.received().len(), 3);
}

/// `genre/all`: pages of 100 until `count`, and the text list in one
/// request with `fmt=txt` and `Accept: text/plain`.
#[test]
fn genres_page_through_and_names_come_as_text() {
    let genre = |n: u32| {
        format!(
            r#"{{"id": "00000000-0000-4000-8000-{n:012}", "name": "g{n}", "disambiguation": ""}}"#
        )
    };
    let page = |offset: u32, items: std::ops::Range<u32>| {
        let genres: Vec<_> = items.map(genre).collect();
        format!(
            r#"{{"genre-count": 102, "genre-offset": {offset}, "genres": [{}]}}"#,
            genres.join(",")
        )
    };
    let server = Server::start(vec![
        Reply::json(200, &page(0, 0..100)),
        Reply::json(200, &page(100, 100..102)),
        Reply::new(200)
            .header("Content-Type", "text/plain; charset=utf-8")
            .body(b"2 tone\n2-step\nzydeco".to_vec()),
    ]);
    let c = client(&server, Throttle::disabled());
    let names: Vec<String> = c.genres().items().map(|g| g.unwrap().name).collect();
    assert_eq!(names.len(), 102);
    assert_eq!(names[101], "g101");
    assert_eq!(
        c.genre_names().send().unwrap(),
        ["2 tone", "2-step", "zydeco"]
    );
    let received = server.received();
    assert_eq!(received[0].target, "/ws/2/genre/all?limit=100&fmt=json");
    assert_eq!(
        received[1].target,
        "/ws/2/genre/all?limit=100&offset=100&fmt=json"
    );
    assert_eq!(received[2].target, "/ws/2/genre/all?fmt=txt");
}

/// A collection's description, then an editor's collections page by page.
#[test]
fn collections_are_looked_up_and_listed_by_editor() {
    let collection = |n: u32, kind: &str, count: &str| {
        format!(
            r#"{{"id": "00000000-0000-4000-8000-{n:012}", "name": "C{n}",
                "editor": "Some Editor", "entity-type": "{kind}", "{count}": {n}}}"#
        )
    };
    let server = Server::start(vec![
        Reply::json(200, &collection(7, "release", "release-count")),
        Reply::json(
            200,
            &format!(
                r#"{{"collection-count": 2, "collection-offset": 0, "collections": [{}, {}]}}"#,
                collection(1, "event", "event-count"),
                collection(2, "work", "work-count")
            ),
        ),
    ]);
    let c = client(&server, Throttle::disabled());
    let id = "00000000-0000-4000-8000-000000000007".parse().unwrap();
    let found = c.collection(id).send().unwrap();
    assert_eq!((found.name.as_str(), found.item_count), ("C7", 7));
    let editor: musicbrainz_api::ids::EditorName = "Some Editor".parse().unwrap();
    let all: Vec<_> = c
        .collections_of(&editor)
        .items()
        .map(|r| r.unwrap().item_count)
        .collect();
    assert_eq!(all, [1, 2]);
    let received = server.received();
    assert_eq!(
        received[0].target,
        "/ws/2/collection/00000000-0000-4000-8000-000000000007?fmt=json"
    );
    assert_eq!(
        received[1].target,
        "/ws/2/collection?editor=Some%20Editor&limit=100&fmt=json"
    );
    // Private collections without a token: refused before sending.
    assert!(c.collections_of(&editor).include_private().send().is_err());
    assert_eq!(server.received().len(), 2);
}

/// A shared limiter applies the strictest interval among the live
/// clients of a host; replacing a client with a laxer one lowers it again.
#[test]
fn the_shared_interval_follows_the_live_clients() {
    let build = |interval: u64| {
        musicbrainz_api_ureq::builder()
            .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
            .base_url(BaseUrl::parse("https://mba3.invalid/ws/2").unwrap())
            .throttle(Throttle::shared().with_interval(Duration::from_secs(interval)))
            .build()
            .unwrap()
    };
    let interval = |c: &musicbrainz_api_ureq::BlockingClient| c.throttle_stats().unwrap().interval;
    let relaxed = build(1);
    let strict = build(10);
    let clone = strict.clone();
    assert_eq!(interval(&relaxed), Duration::from_secs(10));
    drop(strict);
    // A clone keeps the client alive.
    assert_eq!(interval(&relaxed), Duration::from_secs(10));
    drop(clone);
    assert_eq!(interval(&relaxed), Duration::from_secs(1));
    // Rebuilding with another interval is how an application changes it.
    let replacement = build(3);
    assert_eq!(interval(&relaxed), Duration::from_secs(3));
    drop(replacement);
    assert_eq!(interval(&relaxed), Duration::from_secs(1));
}

/// A stored server delay holds requests back after a restart;
/// those whose deadline comes first fail at once, without being sent.
#[test]
fn a_deferral_holds_requests_back() {
    let server = Server::start(vec![Reply::json(200, ARTIST_JSON)]);
    let c = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::isolated())
        .deadline(Duration::from_secs(5))
        .build()
        .unwrap();
    c.defer_until(std::time::SystemTime::now() + Duration::from_secs(60));
    let start = Instant::now();
    let err = c.lookup(nirvana()).send().unwrap_err();
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(matches!(
        err,
        Error::RateLimited {
            cause: RateLimitCause::NoSlotBeforeDeadline,
            ..
        }
    ));
    assert!(server.received().is_empty());
    // The deferral is not a rate-limit response.
    assert_eq!(c.throttle_stats().unwrap().rate_limited_total, 0);
}

/// A handle with a shorter deadline fails at once when the next
/// slot comes after it; the deadline can only become shorter.
#[test]
fn a_handle_deadline_only_shortens_the_client_one() {
    let server = Server::start(vec![
        Reply::json(200, ARTIST_JSON),
        Reply::json(200, ARTIST_JSON),
    ]);
    let build = |deadline: Duration| {
        musicbrainz_api_ureq::builder()
            .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
            .base_url(BaseUrl::parse(&server.base).unwrap())
            .allow_insecure_http()
            .throttle(Throttle::isolated().with_interval(Duration::from_secs(5)))
            .deadline(deadline)
            .build()
            .unwrap()
    };
    let no_slot = |r: Result<Artist, Error>| {
        matches!(
            r,
            Err(Error::RateLimited {
                cause: RateLimitCause::NoSlotBeforeDeadline,
                ..
            })
        )
    };
    let c = build(Duration::from_secs(120));
    c.lookup(nirvana()).send().unwrap();
    // The next slot is 5 s away: a 500 ms handle fails without waiting.
    let start = Instant::now();
    let short = c.with_deadline(Duration::from_millis(500));
    assert!(no_slot(short.lookup(nirvana()).send()));
    // A longer handle made from it keeps the shorter deadline.
    assert!(no_slot(
        short
            .with_deadline(Duration::from_secs(60))
            .lookup(nirvana())
            .send()
    ));
    assert!(start.elapsed() < Duration::from_secs(1));
    assert_eq!(server.received().len(), 1);
    // A handle cannot extend the client's deadline either.
    let strict = build(Duration::from_secs(1));
    strict.lookup(nirvana()).send().unwrap();
    let longer = strict.with_deadline(Duration::from_secs(60));
    let start = Instant::now();
    assert!(no_slot(longer.lookup(nirvana()).send()));
    assert!(start.elapsed() < Duration::from_secs(1));
}
