//! ADR-014 end-to-end: 4 threads and 2 async tasks, one blocking and one
//! async client on the same host, never exceed the shared rate.
#![cfg(all(feature = "ureq", feature = "reqwest"))]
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
    let blocking = BlockingClient::builder()
        .user_agent(ua())
        .base_url(base.clone())
        .allow_insecure_http()
        .throttle(Throttle::shared().interval(interval))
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
        let client = Client::builder()
            .user_agent(ua())
            .base_url(base)
            .allow_insecure_http()
            .throttle(Throttle::shared().interval(interval))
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
    let mut times = sent.lock().unwrap().clone();
    times.sort_unstable();
    let gaps: Vec<_> = times.windows(2).map(|w| w[1] - w[0]).collect();
    let min_gap = gaps.iter().min().copied().unwrap();
    // Responses come back spaced like the requests (local server, no latency jitter beyond a few ms).
    assert!(
        min_gap >= interval - Duration::from_millis(30),
        "min gap {min_gap:?}, gaps {gaps:?}"
    );
}
