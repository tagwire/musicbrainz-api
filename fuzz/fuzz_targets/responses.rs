//! Any status, headers and body, parsed by every kind of endpoint: never a
//! panic (status mapping, 404 rules, disc ID result shapes, text lists…).
#![no_main]

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use musicbrainz_api::endpoint::Endpoint;
use musicbrainz_api::ids::{DiscId, Isrc, Iswc, Mbid, Toc};
use musicbrainz_api::model::{Artist, Collection, Release};
use musicbrainz_api::query::{
    AllGenres, Browse, ByCode, DiscLookup, GenreNames, Lookup, Search, SearchQuery, UrlLookup,
};
use musicbrainz_api::transport::{Headers, RawResponse};

#[derive(Debug, Arbitrary)]
struct Input {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

const ID: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

fn run<E: Endpoint>(ep: &E, input: &Input) {
    let headers: Headers = input
        .headers
        .iter()
        .map(|(k, v)| (k.as_str(), v.clone()))
        .collect();
    let _ = ep.parse(RawResponse::new(input.status, headers, input.body.clone()));
}

fuzz_target!(|input: Input| {
    let artist: Mbid<Artist> = ID.parse().expect("valid");
    let collection: Mbid<Collection> = ID.parse().expect("valid");
    let disc: DiscId = "2y0jFMwYQP7gb9iSUKagmoT6DIw-".parse().expect("valid");
    let toc: Toc = "1 2 9000 150 4000".parse().expect("valid");
    let isrc: Isrc = "USGF19942501".parse().expect("valid");
    let iswc: Iswc = "T0104757278".parse().expect("valid");
    run(&Lookup::new(artist), &input);
    run(&Lookup::new(collection), &input);
    run(&Browse::<Release>::by(artist), &input);
    run(&Search::<Artist>::new(SearchQuery::raw("x")), &input);
    run(&DiscLookup::by_disc_id(disc), &input);
    run(&DiscLookup::by_toc(toc), &input);
    run(&UrlLookup::new(["https://e.org/"]), &input);
    run(
        &UrlLookup::new(["https://e.org/", "https://f.org/"]),
        &input,
    );
    run(&ByCode::new(isrc), &input);
    run(&ByCode::new(iswc), &input);
    run(&AllGenres::new(), &input);
    run(&GenreNames, &input);
});
