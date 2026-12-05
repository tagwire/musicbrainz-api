//! Decoding cost of the largest recorded responses: time (criterion) and
//! peak heap use relative to the body size (printed once per case).
//!
//! `cargo bench --bench decode`
#![allow(
    missing_docs,
    clippy::unwrap_used,
    clippy::print_stdout,
    reason = "benchmark; `criterion_group!` generates an undocumented function"
)]

use criterion::{Criterion, criterion_group, criterion_main};
use musicbrainz_api::endpoint::Endpoint;
use musicbrainz_api::ids::Mbid;
use musicbrainz_api::model::{Artist, Release, Work};
use musicbrainz_api::query::{Browse, Lookup, Search, SearchQuery};
use musicbrainz_api::transport::{Headers, RawResponse};
use peak_alloc::PeakAlloc;

#[global_allocator]
static ALLOCATOR: PeakAlloc = PeakAlloc;

fn fixture(path: &str) -> Vec<u8> {
    std::fs::read(format!(
        "{}/tests/fixtures/{path}",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap()
}

fn response(body: &[u8]) -> RawResponse {
    let headers: Headers = [("content-type", "application/json")].into_iter().collect();
    RawResponse::new(200, headers, body.to_vec())
}

/// Peak heap use while parsing, above what was in use before, as a
/// multiple of the body size.
fn peak_ratio<E: Endpoint>(ep: &E, body: &[u8]) -> f64 {
    let resp = response(body);
    let base = ALLOCATOR.current_usage();
    ALLOCATOR.reset_peak_usage();
    let out = ep.parse(resp);
    let peak = ALLOCATOR.peak_usage().saturating_sub(base);
    assert!(out.is_ok());
    drop(out);
    #[allow(clippy::cast_precision_loss, reason = "a ratio for display")]
    let ratio = peak as f64 / body.len() as f64;
    ratio
}

fn case<E: Endpoint>(c: &mut Criterion, name: &str, ep: &E, path: &str) {
    let body = fixture(path);
    println!(
        "{name}: {} KiB, peak heap while parsing {:.1}× the body",
        body.len() / 1024,
        peak_ratio(ep, &body)
    );
    c.bench_function(name, |b| {
        b.iter_batched(
            || response(&body),
            |resp| ep.parse(resp).unwrap(),
            criterion::BatchSize::LargeInput,
        );
    });
}

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
const NEVERMIND: &str = "b52a8f31-b5ab-34e9-92f4-f5b7110220f0";

fn benches(c: &mut Criterion) {
    let artist: Mbid<Artist> = NIRVANA.parse().unwrap();
    let release: Mbid<Release> = NEVERMIND.parse().unwrap();
    case(
        c,
        "browse releases (streamed)",
        &Browse::<Release>::by(artist),
        "browse-release/by-artist-500-tracks.json",
    );
    case(
        c,
        "search works (through Value)",
        &Search::<Work>::new(SearchQuery::raw("teen spirit")),
        "search-work/teen-spirit.json",
    );
    case(
        c,
        "release with relations (targets through Value)",
        &Lookup::new(release),
        "release/nevermind-cd-rels.json",
    );
}

criterion_group!(decode, benches);
criterion_main!(decode);
