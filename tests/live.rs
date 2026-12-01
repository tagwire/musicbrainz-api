//! Live tests against musicbrainz.org. Ignored by default; run with
//!
//! ```text
//! cargo test --all-features --test live -- --ignored --nocapture
//! ```
//!
//! The User-Agent is the project's ([`project::user_agent`]).
//! `MB_LIVE_total=<n>` changes the number of lookups (default 200).
//! `MB_LIVE_REPORT=<file>` writes the throttle statistics of the phase 0
//! exit run (06-feuille-de-route.md) to that file.
#![cfg(all(feature = "ureq", feature = "reqwest"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    reason = "tests"
)]

use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use musicbrainz_api::prelude::*;

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

#[path = "../xtask/src/project.rs"]
mod project;

use project::user_agent;

fn outcome<T>(r: &Result<T, Error>) -> String {
    match r {
        Ok(_) => "ok".to_owned(),
        Err(e) => format!("ERR {e}"),
    }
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
    let total: u32 = std::env::var("MB_LIVE_total")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(200);
    let start = Instant::now();
    // Timeline written as it happens, so an interrupted run still leaves data.
    let timeline = std::env::var("MB_LIVE_REPORT").ok().map(|p| {
        Arc::new(Mutex::new(
            std::fs::File::create(format!("{p}.timeline")).unwrap(),
        ))
    });
    let log = {
        let timeline = timeline.clone();
        move |line: String| {
            if let Some(f) = &timeline {
                let mut f = f.lock().unwrap();
                writeln!(f, "{:>8.1}s {line}", start.elapsed().as_secs_f64()).unwrap();
                f.flush().unwrap();
            }
        }
    };
    let on_503 = {
        let log = log.clone();
        move |i: &musicbrainz_api::config::RateLimitInfo| {
            log(format!(
                "503 retry-after={:?} -> interval {:?}",
                i.retry_after, i.new_interval
            ));
        }
    };
    let blocking = BlockingClient::builder()
        .user_agent(user_agent())
        .on_rate_limited(on_503.clone())
        .deadline(Duration::from_secs(600))
        .build()
        .unwrap();
    let id: Mbid<Artist> = NIRVANA.parse().unwrap();
    let next = Arc::new(AtomicU32::new(0));
    let failures = Arc::new(AtomicU32::new(0));

    let threads: Vec<_> = (0..4)
        .map(|_| {
            let (c, next, failures, log) = (
                blocking.clone(),
                Arc::clone(&next),
                Arc::clone(&failures),
                log.clone(),
            );
            std::thread::spawn(move || {
                loop {
                    let n = next.fetch_add(1, Ordering::SeqCst);
                    if n >= total {
                        break;
                    }
                    let r = c.lookup(id).send();
                    let s = c.throttle_stats().unwrap();
                    log(format!(
                        "#{n} thread {} interval {:?}",
                        outcome(&r),
                        s.interval
                    ));
                    if r.is_err() {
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
            .on_rate_limited(on_503)
            .deadline(Duration::from_secs(600))
            .build()
            .unwrap();
        let tasks: Vec<_> = (0..2)
            .map(|_| {
                let (c, next, failures, log) = (
                    client.clone(),
                    Arc::clone(&next),
                    Arc::clone(&failures),
                    log.clone(),
                );
                tokio::spawn(async move {
                    loop {
                        let n = next.fetch_add(1, Ordering::SeqCst);
                        if n >= total {
                            break;
                        }
                        let r = c.lookup(id).send().await;
                        let s = c.throttle_stats().unwrap();
                        log(format!(
                            "#{n} task   {} interval {:?}",
                            outcome(&r),
                            s.interval
                        ));
                        if r.is_err() {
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
        "requests: {total}\nfailures: {}\nelapsed: {elapsed:?}\nthroughput: {:.3} req/s\n\
         rate_limited_total (503): {}\nfinal interval: {:?}\nmode: {:?}\nwaited_total: {:?}\n",
        failures.load(Ordering::SeqCst),
        f64::from(total) / elapsed.as_secs_f64(),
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
