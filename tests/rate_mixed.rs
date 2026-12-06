//! Rate limiting end to end: 4 threads and 2 async tasks, one blocking and one
//! async client on the same host, never exceed the shared rate.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::unchecked_time_subtraction,
    reason = "tests"
)]

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{ARTIST_JSON, Reply, Server};
use musicbrainz_api::config::Throttle;
use musicbrainz_api::prelude::*;

#[test]
fn threads_and_tasks_share_the_rate() {
    const TOTAL: u32 = 24;
    let interval = Duration::from_millis(200);
    let server = Server::start((0..TOTAL).map(|_| Reply::json(200, ARTIST_JSON)).collect());
    let base = BaseUrl::parse(&server.base).unwrap();
    let ua = || UserAgent::new("T", "1", Contact::email("t@example.org")).unwrap();
    let blocking = musicbrainz_api_ureq::builder()
        .user_agent(ua())
        .base_url(base.clone())
        .allow_insecure_http()
        .throttle(Throttle::shared().with_interval(interval))
        .build()
        .unwrap();
    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let next = Arc::new(AtomicU32::new(0));
    let sent = Arc::new(Mutex::new(Vec::new()));

    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (c, next, sent) = (blocking.clone(), Arc::clone(&next), Arc::clone(&sent));
            std::thread::spawn(move || {
                while next.fetch_add(1, Ordering::SeqCst) < TOTAL {
                    c.lookup(id).send().unwrap();
                    sent.lock().unwrap().push(Instant::now());
                }
            })
        })
        .collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    rt.block_on(async {
        let client = musicbrainz_api_reqwest::builder()
            .unwrap()
            .user_agent(ua())
            .base_url(base)
            .allow_insecure_http()
            .throttle(Throttle::shared().with_interval(interval))
            .build()
            .unwrap();
        let tasks: Vec<_> = (0..2)
            .map(|_| {
                let (c, next, sent) = (client.clone(), Arc::clone(&next), Arc::clone(&sent));
                tokio::spawn(async move {
                    while next.fetch_add(1, Ordering::SeqCst) < TOTAL {
                        c.lookup(id).send().await.unwrap();
                        sent.lock().unwrap().push(Instant::now());
                    }
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
    });
    for t in threads {
        t.join().unwrap();
    }
    // Rate property, measured where it matters (arrival at the server):
    // any window W holds at most ceil(W / interval) + 1 requests. A thread
    // waking up late for its slot shortens one gap, never the average.
    let mut arrivals: Vec<Instant> = server.received().iter().map(|r| r.at).collect();
    arrivals.sort_unstable();
    assert_eq!(arrivals.len(), TOTAL as usize);
    assert_eq!(sent.lock().unwrap().len(), TOTAL as usize);
    for window_ms in [200u64, 500, 1_000, 2_000] {
        let window = Duration::from_millis(window_ms);
        let bound = usize::try_from(window_ms.div_ceil(200)).unwrap() + 1;
        for (i, start) in arrivals.iter().enumerate() {
            let n = arrivals[i..]
                .iter()
                .take_while(|t| **t - *start < window)
                .count();
            assert!(n <= bound, "{n} requests within {window:?} (bound {bound})");
        }
    }
    // The whole run cannot be faster than the rate allows. The first
    // request of each client also opens its connection, so its arrival
    // lags its slot while the next ones do not: a loaded runner shortens
    // the measured span by tens of milliseconds. Without the limiter, the
    // 24 requests would arrive within a few milliseconds.
    let span = *arrivals.last().unwrap() - arrivals[0];
    assert!(
        span >= interval * (TOTAL - 1) - Duration::from_millis(200),
        "{span:?}"
    );
}
