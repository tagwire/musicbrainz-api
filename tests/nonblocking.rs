//! Async client: `reqwest` transport on tokio, and a transport that runs
//! without any async runtime: the core does not depend on tokio.
#![cfg(feature = "async")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests"
)]

mod common;

use std::future::Future;
use std::pin::pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::time::Duration;

use common::{ARTIST_JSON, Reply, Server};
use musicbrainz_api::config::{Throttle, Timeouts};
use musicbrainz_api::prelude::*;
use musicbrainz_api::transport::{
    AsyncTransport, BlockingTransport, HttpRequest, RawResponse, TransportError,
};

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

fn ua() -> UserAgent {
    UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap()
}
#[tokio::test]
async fn reqwest_lookup_retry_and_limits() {
    let server = Server::start(vec![
        Reply::new(503).header("Retry-After", "0"),
        Reply::json(200, ARTIST_JSON),
        Reply::json(200, &format!("{{\"pad\":\"{}\"}}", "x".repeat(5_000))),
    ]);
    let client = musicbrainz_api_reqwest::builder()
        .unwrap()
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::isolated().with_interval(Duration::from_millis(20)))
        .max_body(1_000)
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let artist = client
        .lookup(id)
        .with(ArtistInc::Tags)
        .send()
        .await
        .unwrap();
    assert_eq!(artist.name, "Nirvana");
    let reqs = server.received();
    assert_eq!(reqs.len(), 2);
    assert_eq!(
        reqs[1].target,
        format!("/ws/2/artist/{NIRVANA}?inc=tags&fmt=json")
    );
    assert!(matches!(
        client.lookup(id).send().await,
        Err(Error::BodyTooLarge { limit: 1_000, .. })
    ));
}
/// The limit applies to the decompressed body: a small gzip body that
/// inflates past it is refused (decompression bomb).
#[tokio::test]
async fn reqwest_body_limit_applies_after_decompression() {
    use std::io::Write as _;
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
    let client = musicbrainz_api_reqwest::builder()
        .unwrap()
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .max_body(10_000)
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    assert!(matches!(
        client.lookup(id).send().await,
        Err(Error::BodyTooLarge { limit: 10_000, .. })
    ));
    // The transport asked for gzip: the refused body was really compressed.
    assert!(
        server.received()[0]
            .header("accept-encoding")
            .unwrap_or_default()
            .contains("gzip")
    );
}

#[tokio::test]
async fn reqwest_follows_redirects_through_the_core() {
    let server = Server::start(vec![
        Reply::new(307).header("Location", &format!("/ws/2/artist/{NIRVANA}?moved=1")),
        Reply::json(200, ARTIST_JSON),
    ]);
    let client = musicbrainz_api_reqwest::builder()
        .unwrap()
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    assert_eq!(client.lookup(id).send().await.unwrap().name, "Nirvana");
    assert!(server.received()[1].target.ends_with("moved=1"));
}

/// An application client that follows redirects itself bypasses the
/// crate's policy: its response is refused.
#[tokio::test]
async fn an_application_client_following_redirects_is_refused() {
    use musicbrainz_api_reqwest::{ReqwestTransport, reqwest};
    let server = Server::start(vec![
        Reply::new(302).header("Location", &format!("/ws/2/artist/{NIRVANA}?moved=1")),
        Reply::json(200, ARTIST_JSON),
    ]);
    let client = musicbrainz_api::ClientBuilder::new_async()
        .transport(ReqwestTransport::from_client(reqwest::Client::new()))
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let err = client.lookup(id).send().await.unwrap_err();
    assert!(err.to_string().contains("transport error"), "{err:?}");
    let source = std::error::Error::source(&err).unwrap().source().unwrap();
    assert!(
        source.to_string().contains("followed a redirect"),
        "{source}"
    );
}

/// `from_builder` disables the redirects of the application's builder: the
/// crate's policy applies, and the redirect is followed by the core.
#[tokio::test]
async fn an_application_builder_gets_the_crate_redirect_policy() {
    use musicbrainz_api_reqwest::{ReqwestTransport, reqwest};
    let server = Server::start(vec![
        Reply::new(302).header("Location", &format!("/ws/2/artist/{NIRVANA}?moved=1")),
        Reply::json(200, ARTIST_JSON),
    ]);
    let builder = reqwest::Client::builder().redirect(reqwest::redirect::Policy::limited(10));
    let client = musicbrainz_api::ClientBuilder::new_async()
        .transport(ReqwestTransport::from_builder(builder).unwrap())
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    assert_eq!(client.lookup(id).send().await.unwrap().name, "Nirvana");
    assert!(server.received()[1].target.ends_with("moved=1"));
}

/// An `AsyncTransport` with no runtime at all: sends with ureq inline and
/// sleeps with a thread-based timer future.
struct NoRuntimeTransport(musicbrainz_api_ureq::UreqTransport);

struct Sleep {
    deadline: std::time::Instant,
    started: bool,
}

impl Future for Sleep {
    type Output = ();
    fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
        if std::time::Instant::now() >= self.deadline {
            return Poll::Ready(());
        }
        if !self.started {
            self.started = true;
            let waker = cx.waker().clone();
            let deadline = self.deadline;
            std::thread::spawn(move || {
                std::thread::sleep(deadline.saturating_duration_since(std::time::Instant::now()));
                waker.wake();
            });
        }
        Poll::Pending
    }
}

impl AsyncTransport for NoRuntimeTransport {
    fn send(
        &self,
        req: HttpRequest,
        timeouts: &Timeouts,
        max_body: usize,
    ) -> impl Future<Output = Result<RawResponse, TransportError>> + Send {
        std::future::ready(self.0.send(req, timeouts, max_body))
    }

    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send {
        Sleep {
            deadline: std::time::Instant::now() + d,
            started: false,
        }
    }
}

/// Minimal executor: polls on the current thread, parks between wake-ups.
fn block_on<F: Future>(f: F) -> F::Output {
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut f = pin!(f);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

#[test]
fn async_client_runs_without_tokio() {
    let server = Server::start(vec![
        Reply::new(503).header("Retry-After", "0"),
        Reply::json(200, ARTIST_JSON),
    ]);
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::isolated().with_interval(Duration::from_millis(30)))
        .transport(NoRuntimeTransport(
            musicbrainz_api_ureq::UreqTransport::new(),
        ))
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let artist = block_on(client.lookup(id).send()).unwrap();
    assert_eq!(artist.name, "Nirvana");
    assert_eq!(server.received().len(), 2);
}

/// The future of `send()` is `Send`, so it can be spawned on a multi-thread runtime.
#[test]
fn send_future_is_send() {
    fn assert_send<T: Send>(_: &T) {}
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(ua())
        .transport(NoRuntimeTransport(
            musicbrainz_api_ureq::UreqTransport::new(),
        ))
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let fut = client.lookup(id).send();
    assert_send(&fut);
}
#[tokio::test]
async fn item_stream_walks_every_page() {
    use futures_core::Stream;

    let server = Server::start(vec![
        Reply::json(200, &common::release_page(3, 0, 2)),
        Reply::json(200, &common::release_page(3, 2, 1)),
    ]);
    let client = musicbrainz_api_reqwest::builder()
        .unwrap()
        .user_agent(ua())
        .base_url(BaseUrl::parse(&server.base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::disabled())
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let mut stream = client
        .browse::<musicbrainz_api::model::Release>()
        .by(id)
        .items();
    let mut n = 0;
    while let Some(item) =
        std::future::poll_fn(|cx| std::pin::Pin::new(&mut stream).poll_next(cx)).await
    {
        item.unwrap();
        n += 1;
    }
    assert_eq!(n, 3);
    assert_eq!(server.received().len(), 2);
}

/// Answers every request with the same artist, without any network, and
/// sleeps and reads the time on tokio's clock.
struct TokioClockTransport;
impl AsyncTransport for TokioClockTransport {
    fn send(
        &self,
        _req: HttpRequest,
        _timeouts: &Timeouts,
        _max_body: usize,
    ) -> impl Future<Output = Result<RawResponse, TransportError>> + Send {
        std::future::ready(Ok(RawResponse::new(
            200,
            musicbrainz_api::transport::Headers::new(),
            ARTIST_JSON.as_bytes().to_vec(),
        )))
    }

    fn sleep(&self, d: Duration) -> impl Future<Output = ()> + Send {
        tokio::time::sleep(d)
    }

    fn now(&self) -> std::time::Instant {
        tokio::time::Instant::now().into_std()
    }
}

/// Under tokio's paused time, the core reads the transport's clock,
/// so waits do not pile up. 10 lookups take 9 intervals of virtual time,
/// and none fails on a 10 s deadline.
#[tokio::test(start_paused = true)]
async fn paused_time_spaces_requests_by_one_interval() {
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(ua())
        .transport(TokioClockTransport)
        .throttle(Throttle::isolated())
        // Isolated from the other tests: needs the opt-in on musicbrainz.org.
        .i_have_permission_to_exceed_rate_limit()
        .deadline(Duration::from_secs(10))
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let start = tokio::time::Instant::now();
    for _ in 0..12 {
        client.lookup(id).send().await.unwrap();
    }
    assert_eq!(start.elapsed(), Duration::from_millis(1100) * 11);
}

/// `ReqwestTransport` reads the clock its sleeps use.
#[tokio::test(start_paused = true)]
async fn reqwest_transport_reads_tokio_time() {
    let transport = musicbrainz_api_reqwest::ReqwestTransport::new().unwrap();
    let before = transport.now();
    tokio::time::sleep(Duration::from_secs(3_600)).await;
    assert!(transport.now() - before >= Duration::from_secs(3_600));
}

/// Requests cancelled while they wait for their slot give it
/// back, so they leave no dead time behind them.
#[tokio::test(start_paused = true)]
async fn cancelled_waits_leave_no_dead_time() {
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(ua())
        .transport(TokioClockTransport)
        .throttle(Throttle::isolated().with_interval(Duration::from_secs(3)))
        // Isolated from the other tests: needs the opt-in on musicbrainz.org.
        .i_have_permission_to_exceed_rate_limit()
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    client.lookup(id).send().await.unwrap();
    let start = tokio::time::Instant::now();
    for _ in 0..5 {
        let cancelled =
            tokio::time::timeout(Duration::from_millis(500), client.lookup(id).send()).await;
        assert!(cancelled.is_err());
    }
    // The next request goes out 3 s after the one sent, not after the five
    // cancelled slots (18 s when cancelled slots were lost).
    client.lookup(id).send().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(3));
    assert_eq!(client.throttle_stats().unwrap().queued, 0);
}

/// An async handle with a shorter deadline fails at once, and the
/// client itself keeps its own deadline.
#[tokio::test(start_paused = true)]
async fn a_handle_deadline_bounds_one_call() {
    let client = musicbrainz_api::ClientBuilder::new_async()
        .user_agent(ua())
        .transport(TokioClockTransport)
        .throttle(Throttle::isolated().with_interval(Duration::from_secs(3)))
        // Isolated from the other tests: needs the opt-in on musicbrainz.org.
        .i_have_permission_to_exceed_rate_limit()
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    client.lookup(id).send().await.unwrap();
    let start = tokio::time::Instant::now();
    let short = client.with_deadline(Duration::from_secs(1));
    assert!(matches!(
        short.lookup(id).send().await,
        Err(Error::RateLimited {
            cause: RateLimitCause::NoSlotBeforeDeadline,
            ..
        })
    ));
    assert_eq!(start.elapsed(), Duration::ZERO);
    client.lookup(id).send().await.unwrap();
    assert_eq!(start.elapsed(), Duration::from_secs(3));
}
