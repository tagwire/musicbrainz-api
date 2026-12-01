//! Live tests against musicbrainz.org. Ignored by default; run with
//!
//! ```text
//! MB_CONTACT=<e-mail or URL> cargo test --all-features --test live -- --ignored --nocapture
//! ```
//!
//! `MB_LIVE_REPORT=<file>` writes the throttle statistics of the phase 0
//! exit run (06-feuille-de-route.md) to that file.
#![cfg(all(feature = "ureq", feature = "reqwest"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    reason = "tests"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use musicbrainz_api::prelude::*;

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

fn user_agent() -> UserAgent {
    let contact = std::env::var("MB_CONTACT").expect("set MB_CONTACT");
    let contact = if contact.contains('@') {
        Contact::email(contact)
    } else {
        Contact::url(contact)
    };
    UserAgent::new(
        "musicbrainz-api-live-tests",
        env!("CARGO_PKG_VERSION"),
        contact,
    )
    .unwrap()
}

#[test]
#[ignore = "network: musicbrainz.org"]
fn lookup_nirvana() {
    let client = BlockingClient::builder()
        .user_agent(user_agent())
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let artist = client.lookup(id).with(ArtistInc::Aliases).send().unwrap();
    assert_eq!(artist.name, "Nirvana");
}

/// Phase 0 exit criterion: 4 threads and 2 async tasks run 200 lookups
/// together; 0 failure, at most a few absorbed 503.
#[test]
#[ignore = "network: musicbrainz.org, about 4 minutes"]
fn two_hundred_lookups_from_threads_and_tasks() {
    const TOTAL: u32 = 200;
    let blocking = BlockingClient::builder()
        .user_agent(user_agent())
        .deadline(Duration::from_secs(600))
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let next = Arc::new(AtomicU32::new(0));
    let failures = Arc::new(AtomicU32::new(0));
    let start = Instant::now();

    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (c, next, failures) = (blocking.clone(), Arc::clone(&next), Arc::clone(&failures));
            std::thread::spawn(move || {
                while next.fetch_add(1, Ordering::SeqCst) < TOTAL {
                    if c.lookup(id).send().is_err() {
                        failures.fetch_add(1, Ordering::SeqCst);
                    }
                }
            })
        })
        .collect();

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        let client = Client::builder()
            .user_agent(user_agent())
            .deadline(Duration::from_secs(600))
            .build()
            .unwrap();
        let tasks: Vec<_> = (0..2)
            .map(|_| {
                let (c, next, failures) =
                    (client.clone(), Arc::clone(&next), Arc::clone(&failures));
                tokio::spawn(async move {
                    while next.fetch_add(1, Ordering::SeqCst) < TOTAL {
                        if c.lookup(id).send().await.is_err() {
                            failures.fetch_add(1, Ordering::SeqCst);
                        }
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

    let elapsed = start.elapsed();
    let stats = blocking.throttle_stats().unwrap();
    let report = format!(
        "requests: {TOTAL}\nfailures: {}\nelapsed: {elapsed:?}\nthroughput: {:.3} req/s\n\
         rate_limited_total (503): {}\nfinal interval: {:?}\nmode: {:?}\nwaited_total: {:?}\n",
        failures.load(Ordering::SeqCst),
        f64::from(TOTAL) / elapsed.as_secs_f64(),
        stats.rate_limited_total,
        stats.interval,
        stats.mode,
        stats.waited_total,
    );
    if let Ok(path) = std::env::var("MB_LIVE_REPORT") {
        std::fs::write(path, &report).unwrap();
    }
    assert_eq!(failures.load(Ordering::SeqCst), 0, "{report}");
}
