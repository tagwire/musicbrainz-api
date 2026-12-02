//! `Retry-After` and the rate-limit headers of a 503: never a panic, and a
//! delay in seconds is read exactly.
#![no_main]

use std::time::{Duration, SystemTime};

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use musicbrainz_api::__fuzz;
use musicbrainz_api::transport::Headers;

#[derive(Debug, Arbitrary)]
struct Input {
    value: String,
    wall_secs: u32,
    headers: Vec<(String, String)>,
}

fuzz_target!(|input: Input| {
    let wall = SystemTime::UNIX_EPOCH + Duration::from_secs(u64::from(input.wall_secs));
    let parsed = __fuzz::parse_retry_after(&input.value, wall);
    if let Ok(secs) = input.value.trim().parse::<u64>() {
        assert_eq!(parsed, Some(Duration::from_secs(secs)));
    }
    let headers: Headers = input
        .headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    let _ = __fuzz::rate_limit_scope(&headers);
});
