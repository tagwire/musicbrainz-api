//! ADR-014, level 2: three real processes, each with its own process-wide
//! limiter, share one rate through the slot file.
//!
//! The test binary runs itself three times as children (the ignored test
//! below, selected with an environment variable).
#![cfg(all(feature = "cross-process", feature = "ureq"))]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    reason = "tests"
)]

mod common;

use std::process::Command;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use common::{ARTIST_JSON, Reply, Server};
use musicbrainz_api::config::Throttle;
use musicbrainz_api::prelude::*;

const ROLE: &str = "MB_CROSS_PROCESS_CHILD";
const INTERVAL: Duration = Duration::from_millis(250);
const PER_CHILD: usize = 4;

#[test]
fn three_processes_share_the_rate() {
    if std::env::var_os(ROLE).is_some() {
        return;
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mb-xproc-{}-{nanos}", std::process::id()));
    let server = Server::start(
        (0..3 * PER_CHILD)
            .map(|_| Reply::json(200, ARTIST_JSON))
            .collect(),
    );
    let exe = std::env::current_exe().unwrap();
    let children: Vec<_> = (0..3)
        .map(|_| {
            Command::new(&exe)
                .args([
                    "child_process_lookups",
                    "--exact",
                    "--ignored",
                    "--test-threads=1",
                ])
                .env(ROLE, "1")
                .env("MB_XPROC_BASE", &server.base)
                .env("MB_XPROC_DIR", &dir)
                .spawn()
                .unwrap()
        })
        .collect();
    for mut c in children {
        assert!(c.wait().unwrap().success(), "a child process failed");
    }
    let mut arrivals: Vec<Instant> = server.received().iter().map(|r| r.at).collect();
    arrivals.sort_unstable();
    assert_eq!(arrivals.len(), 3 * PER_CHILD);
    // Without coordination, three processes would send three requests at
    // once; with it, any window W holds at most ceil(W / interval) + 1.
    for window_ms in [250u64, 500, 1_000] {
        let window = Duration::from_millis(window_ms);
        let bound = usize::try_from(window_ms.div_ceil(250)).unwrap() + 1;
        for (i, start) in arrivals.iter().enumerate() {
            let n = arrivals[i..]
                .iter()
                .take_while(|t| **t - *start < window)
                .count();
            assert!(n <= bound, "{n} requests within {window:?} (bound {bound})");
        }
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
#[ignore = "child process of three_processes_share_the_rate"]
fn child_process_lookups() {
    let (Ok(base), Ok(dir)) = (
        std::env::var("MB_XPROC_BASE"),
        std::env::var("MB_XPROC_DIR"),
    ) else {
        return;
    };
    let client = BlockingClient::builder()
        .user_agent(UserAgent::new("Test", "1.0", Contact::email("test@example.org")).unwrap())
        .base_url(BaseUrl::parse(&base).unwrap())
        .allow_insecure_http()
        .throttle(Throttle::shared().interval(INTERVAL))
        .coordinate_across_processes_in(dir)
        .build()
        .unwrap();
    let id: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    for _ in 0..PER_CHILD {
        client.lookup(id).send().unwrap();
    }
}
