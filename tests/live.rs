//! Live tests against musicbrainz.org. Ignored by default; run with
//!
//! ```text
//! cargo test --all-features --test live -- --ignored --nocapture
//! ```
//!
//! The User-Agent is the project's ([`project::user_agent`]).
//! `MB_LIVE_TOTAL=<n>` changes the number of lookups (default 200).
//! `MB_LIVE_REPORT=<file>` writes the throttle statistics of the phase 0
//! exit run to that file, and a timeline to `<file>.timeline`.
//!
//! The rate-limiter calibration session (ADR-024) runs separately:
//!
//! ```text
//! MB_LIVE_SECONDS=3600 MB_LIVE_REPORT=calibration.txt \
//!   cargo test --all-features --test live calibration_session -- --ignored --nocapture
//! ```
#![cfg(all(feature = "ureq", feature = "reqwest"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::many_single_char_names,
    clippy::indexing_slicing,
    clippy::print_stdout,
    reason = "tests"
)]

use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use musicbrainz_api::config::ThrottleMode;
use musicbrainz_api::model::{Recording, Release, ReleaseGroup};
use musicbrainz_api::prelude::*;

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
const ARTISTS: [&str; 4] = [
    NIRVANA,
    "b10bbbfc-cf9e-42e0-be17-e2c3e1d2600d",
    "87c5dedd-371d-4a53-9f7f-80522fb7f3cb",
    "b972f589-fb0e-474e-b64a-803b0364fa75",
];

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
    let total: u32 = std::env::var("MB_LIVE_TOTAL")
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

/// One request of the calibration mix: lookups, browses and searches, so
/// that the session looks like an application's traffic.
fn mixed_request(c: &BlockingClient, n: u32) -> Result<(), Error> {
    let artist: Mbid<Artist> = ARTISTS[n as usize % ARTISTS.len()].parse().unwrap();
    let words = ["love", "blue", "night", "home", "river", "light", "time"];
    let word = words[n as usize % words.len()];
    match n % 6 {
        0 | 1 => c.lookup(artist).with(ArtistInc::Aliases).send().map(drop),
        2 => c.browse::<ReleaseGroup>().by(artist).send().map(drop),
        3 => c.browse::<Release>().by(artist).send().map(drop),
        4 => c
            .search::<Recording>(RecordingQuery::new().recording(word))
            .send()
            .map(drop),
        _ => c
            .search::<Release>(ReleaseQuery::new().release(word))
            .send()
            .map(drop),
    }
}

/// ADR-024 calibration session: requests from 2 threads for
/// `MB_LIVE_SECONDS` (default 1 h), then the 4 criteria are measured:
/// share of `503` among the responses, useful throughput, longest return
/// to the nominal interval, failures. The criteria are reported, not
/// asserted: they depend on the network the session runs from.
#[test]
#[ignore = "network: musicbrainz.org, 1 hour by default"]
fn calibration_session() {
    let seconds: u64 = std::env::var("MB_LIVE_SECONDS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(3_600);
    let duration = Duration::from_secs(seconds);
    let start = Instant::now();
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
                "503 retry-after={:?} -> interval {:?} saturated={}",
                i.retry_after, i.new_interval, i.saturated
            ));
        }
    };
    let client = BlockingClient::builder()
        .user_agent(user_agent())
        .on_rate_limited(on_503)
        .build()
        .unwrap();

    let next = Arc::new(AtomicU32::new(0));
    let ok = Arc::new(AtomicU32::new(0));
    let failures = Arc::new(AtomicU32::new(0));
    // Start of the current non-nominal period, and the longest one.
    let slowed_since: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
    let longest_recovery = Arc::new(Mutex::new(Duration::ZERO));

    let threads: Vec<_> = (0..2)
        .map(|_| {
            let (c, next, ok, failures, log, slowed_since, longest) = (
                client.clone(),
                Arc::clone(&next),
                Arc::clone(&ok),
                Arc::clone(&failures),
                log.clone(),
                Arc::clone(&slowed_since),
                Arc::clone(&longest_recovery),
            );
            std::thread::spawn(move || {
                while start.elapsed() < duration {
                    let n = next.fetch_add(1, Ordering::SeqCst);
                    let r = mixed_request(&c, n);
                    let s = c.throttle_stats().unwrap();
                    {
                        let mut since = slowed_since.lock().unwrap();
                        match (s.mode, *since) {
                            (ThrottleMode::Nominal, Some(t)) => {
                                let mut l = longest.lock().unwrap();
                                *l = (*l).max(t.elapsed());
                                log(format!("nominal again after {:?}", t.elapsed()));
                                *since = None;
                            }
                            (mode, None) if mode != ThrottleMode::Nominal => {
                                *since = Some(Instant::now());
                            }
                            _ => {}
                        }
                    }
                    if r.is_ok() {
                        ok.fetch_add(1, Ordering::SeqCst);
                    } else {
                        failures.fetch_add(1, Ordering::SeqCst);
                    }
                    // Like an application would: do not hammer a saturated
                    // limiter whose requests fail at once.
                    let saturated = matches!(
                        r,
                        Err(Error::RateLimited {
                            saturated: true,
                            ..
                        })
                    );
                    if saturated {
                        std::thread::sleep(Duration::from_secs(5));
                    }
                    log(format!(
                        "#{n} {} interval {:?} mode {:?}",
                        outcome(&r),
                        s.interval,
                        s.mode
                    ));
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }

    let elapsed = start.elapsed();
    let stats = client.throttle_stats().unwrap();
    let ok = ok.load(Ordering::SeqCst);
    let failures = failures.load(Ordering::SeqCst);
    let rate_limited = stats.rate_limited_total;
    let responses = u64::from(ok) + u64::from(failures) + rate_limited;
    #[allow(clippy::cast_precision_loss, reason = "report")]
    let share_503 = 100.0 * rate_limited as f64 / responses.max(1) as f64;
    let throughput = f64::from(ok) / elapsed.as_secs_f64();
    let longest = *longest_recovery.lock().unwrap();
    let still_slowed = slowed_since.lock().unwrap().map(|t| t.elapsed());
    let verdict = |pass: bool| if pass { "PASS" } else { "FAIL" };
    let report = format!(
        "duration: {elapsed:?}\nsuccesses: {ok}\nfailures: {failures}\n\
         rate_limited_total (503): {rate_limited}\n\
         final interval: {:?}\nmode: {:?}\nwaited_total: {:?}\n\n\
         ADR-024 criteria\n\
         - 503 share < 1 %: {share_503:.2} % {}\n\
         - useful throughput >= 0.85 req/s: {throughput:.3} req/s {}\n\
         - return to nominal <= 3 min: longest {longest:?}{} {}\n\
         - no failure before the deadline: {failures} {}\n",
        stats.interval,
        stats.mode,
        stats.waited_total,
        verdict(share_503 < 1.0),
        verdict(throughput >= 0.85),
        still_slowed.map_or(String::new(), |d| format!(
            ", still slowed for {d:?} at the end"
        )),
        verdict(
            longest <= Duration::from_secs(180)
                && still_slowed.is_none_or(|d| d <= Duration::from_secs(180))
        ),
        verdict(failures == 0),
    );
    println!("{report}");
    if let Ok(path) = std::env::var("MB_LIVE_REPORT") {
        std::fs::write(path, &report).unwrap();
    }
}
