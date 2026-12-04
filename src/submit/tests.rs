#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::panic,
    reason = "tests"
)]

use super::*;
use crate::auth::Auth;
use crate::config::{ConfigError, Contact, SecretString, Settings, UserAgent};
use crate::endpoint::build_request;
use crate::transport::HttpRequest;

const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";
const NEVERMIND_RG: &str = "1b022e01-4da6-387b-8658-8678046e4cef";
const RELEASE: &str = "b3b7e934-445b-4c68-a097-730c6a6d47e6";
const RECORDING: &str = "fcbcdc39-8851-4efc-a02a-ab0e13be224f";
const COLLECTION: &str = "f34c079d-374e-4436-9448-da92dedef3cd";

const HEAD: &str = concat!(
    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
    r##"<metadata xmlns="http://musicbrainz.org/ns/mmd-2.0#">"##
);

fn settings_named(name: &str) -> Settings {
    Settings {
        user_agent: Some(UserAgent::new(name, "1.0-rc1", Contact::email("t@e.org")).unwrap()),
        auth: Some(Auth::fixed(SecretString::new("t"))),
        ..Settings::default()
    }
}

fn settings() -> Settings {
    settings_named("Test")
}

fn request<S: Endpoint>(ep: &S) -> HttpRequest {
    build_request(&settings(), ep).unwrap()
}

fn body(req: &HttpRequest) -> String {
    String::from_utf8(req.body.as_ref().unwrap().bytes.clone()).unwrap()
}

fn invalid<S: Endpoint>(ep: &S) -> String {
    match build_request(&settings(), ep) {
        Err(Error::InvalidInput { reason, .. }) => reason,
        other => panic!("expected InvalidInput, got {:?}", other.map(|r| r.url)),
    }
}

fn artist() -> Mbid<Artist> {
    NIRVANA.parse().unwrap()
}

#[test]
fn tag_votes_post_explicit_votes_grouped_by_entity_kind() {
    let rg: Mbid<ReleaseGroup> = NEVERMIND_RG.parse().unwrap();
    let ep = TagVotes::new()
        .upvote(artist(), ["grunge", "rock"])
        .downvote(rg, ["pop"])
        .withdraw(artist(), ["rock", "seattle, wa"]);
    assert_eq!(ep.auth(), AuthRequirement::Required);
    let req = request(&ep);
    assert_eq!(req.method, Method::Post);
    assert_eq!(
        req.url,
        "https://musicbrainz.org/ws/2/tag?client=Test-1.0.rc1&fmt=json"
    );
    assert_eq!(
        req.header("content-type"),
        Some("application/xml; charset=UTF-8")
    );
    assert_eq!(req.header("accept"), Some("application/json"));
    // The later vote on `rock` replaces the earlier one; a withdrawn tag
    // may hold a comma (old tags do).
    assert_eq!(
        body(&req),
        format!(
            "{HEAD}<artist-list><artist id=\"{NIRVANA}\"><user-tag-list>\
             <user-tag vote=\"upvote\"><name>grunge</name></user-tag>\
             <user-tag vote=\"withdraw\"><name>rock</name></user-tag>\
             <user-tag vote=\"withdraw\"><name>seattle, wa</name></user-tag>\
             </user-tag-list></artist></artist-list>\
             <release-group-list><release-group id=\"{NEVERMIND_RG}\"><user-tag-list>\
             <user-tag vote=\"downvote\"><name>pop</name></user-tag>\
             </user-tag-list></release-group></release-group-list></metadata>"
        )
    );
}

#[test]
fn tag_names_are_checked_before_sending() {
    assert!(invalid(&TagVotes::new()).contains("nothing to submit"));
    assert!(invalid(&TagVotes::new().upvote(artist(), Vec::<String>::new())).contains("nothing"));
    assert!(invalid(&TagVotes::new().upvote(artist(), ["  "])).contains("empty"));
    assert!(invalid(&TagVotes::new().upvote(artist(), ["rock, pop"])).contains("comma"));
    assert!(invalid(&TagVotes::new().downvote(artist(), ["a,b"])).contains("comma"));
    assert!(invalid(&TagReplacement::new().set(artist(), ["a,b"])).contains("comma"));
    assert!(invalid(&TagReplacement::new()).contains("nothing"));
}

#[test]
fn tag_replacement_sends_no_vote_and_may_clear() {
    let rg: Mbid<ReleaseGroup> = NEVERMIND_RG.parse().unwrap();
    let ep = TagReplacement::new()
        .set(artist(), ["noise"])
        .set(rg, Vec::<String>::new())
        .set(artist(), ["grunge", "<rock & roll>", "grunge"]);
    let req = request(&ep);
    assert_eq!(
        req.url,
        "https://musicbrainz.org/ws/2/tag?client=Test-1.0.rc1&fmt=json"
    );
    assert_eq!(
        body(&req),
        format!(
            "{HEAD}<artist-list><artist id=\"{NIRVANA}\"><user-tag-list>\
             <user-tag><name>grunge</name></user-tag>\
             <user-tag><name>&lt;rock &amp; roll&gt;</name></user-tag>\
             </user-tag-list></artist></artist-list>\
             <release-group-list><release-group id=\"{NEVERMIND_RG}\">\
             <user-tag-list></user-tag-list></release-group></release-group-list></metadata>"
        )
    );
}

#[test]
fn ratings_are_0_to_100() {
    let rg: Mbid<ReleaseGroup> = NEVERMIND_RG.parse().unwrap();
    let ep = Ratings::new()
        .rate(artist(), 100)
        .remove(rg)
        .rate(artist(), 80);
    let req = request(&ep);
    assert_eq!(
        req.url,
        "https://musicbrainz.org/ws/2/rating?client=Test-1.0.rc1&fmt=json"
    );
    assert_eq!(
        body(&req),
        format!(
            "{HEAD}<artist-list><artist id=\"{NIRVANA}\"><user-rating>80</user-rating>\
             </artist></artist-list><release-group-list><release-group id=\"{NEVERMIND_RG}\">\
             <user-rating>0</user-rating></release-group></release-group-list></metadata>"
        )
    );
    assert!(invalid(&Ratings::new().rate(artist(), 101)).contains("above 100"));
    assert!(invalid(&Ratings::new()).contains("nothing"));
}

#[test]
fn barcodes_and_isrcs_carry_an_edit_note() {
    let release: Mbid<Release> = RELEASE.parse().unwrap();
    let ep = Barcodes::new()
        .set(release, "036000291452".parse().unwrap())
        .set(release, "5099749534728".parse().unwrap())
        .edit_note("From the cover & the disc");
    let req = request(&ep);
    assert_eq!(
        req.url,
        "https://musicbrainz.org/ws/2/release?client=Test-1.0.rc1&fmt=json"
    );
    assert_eq!(
        body(&req),
        format!(
            "{HEAD}<edit-note>From the cover &amp; the disc</edit-note>\
             <release-list><release id=\"{RELEASE}\"><barcode>5099749534728</barcode>\
             </release></release-list></metadata>"
        )
    );

    let recording: Mbid<Recording> = RECORDING.parse().unwrap();
    let ep = Isrcs::new()
        .add(recording, "USGF19942501".parse().unwrap())
        .add(recording, "GBAYE0601498".parse().unwrap())
        .add(recording, "us-gf1-99-42501".parse().unwrap());
    let req = request(&ep);
    assert_eq!(
        req.url,
        "https://musicbrainz.org/ws/2/recording?client=Test-1.0.rc1&fmt=json"
    );
    assert_eq!(
        body(&req),
        format!(
            "{HEAD}<recording-list><recording id=\"{RECORDING}\"><isrc-list count=\"2\">\
             <isrc id=\"USGF19942501\"/><isrc id=\"GBAYE0601498\"/></isrc-list>\
             </recording></recording-list></metadata>"
        )
    );
    assert!(invalid(&Barcodes::new()).contains("nothing"));
    assert!(invalid(&Isrcs::new()).contains("nothing"));
}

#[test]
fn submissions_need_a_token() {
    let mut no_token = settings();
    no_token.auth = None;
    let ep = Ratings::new().rate(artist(), 20);
    assert!(matches!(
        build_request(&no_token, &ep),
        Err(Error::Config(ConfigError::MissingToken))
    ));
}

#[test]
fn collection_changes_are_split_by_count_and_url_length() {
    let collection: Mbid<Collection> = COLLECTION.parse().unwrap();
    let ids: Vec<Mbid<Release>> = (0..401u128)
        .map(|n| Mbid::from_uuid(uuid::Uuid::from_u128(n)))
        .collect();
    let plan = plan_collection_edit(&settings(), collection, &ids, Method::Put).unwrap();
    let ranges: Vec<_> = plan.iter().map(|(r, _)| r.clone()).collect();
    assert_eq!(ranges, [0..400, 400..401]);
    let last = build_request(&settings(), &plan[1].1).unwrap();
    assert_eq!(last.method, Method::Put);
    assert_eq!(
        last.url,
        format!(
            "https://musicbrainz.org/ws/2/collection/{COLLECTION}/releases/\
             00000000-0000-0000-0000-000000000190?client=Test-1.0.rc1&fmt=json"
        )
    );
    assert!(last.body.is_none());
    let first = build_request(&settings(), &plan[0].1).unwrap();
    assert!(first.url.contains(
        "/releases/00000000-0000-0000-0000-000000000000;00000000-0000-0000-0000-000000000001;"
    ));

    // A long `client` value leaves room for fewer identifiers.
    let long = settings_named(&"N".repeat(2000));
    let rgs: Vec<Mbid<ReleaseGroup>> = (0..400u128)
        .map(|n| Mbid::from_uuid(uuid::Uuid::from_u128(n)))
        .collect();
    let plan = plan_collection_edit(&long, collection, &rgs, Method::Delete).unwrap();
    assert!(plan.len() == 2, "{:?}", plan.iter().map(|(r, _)| r.clone()));
    assert_eq!(plan[0].0.start, 0);
    assert_eq!(plan[1].0.end, 400);
    for (_, edit) in &plan {
        let req = build_request(&long, edit).unwrap();
        assert!(req.url.len() <= 16 * 1024);
        assert!(req.url.contains("/release-groups/"));
        assert_eq!(req.method, Method::Delete);
    }

    // Nothing to change: no request at all.
    assert!(
        plan_collection_edit::<Release>(&settings(), collection, &[], Method::Put)
            .unwrap()
            .is_empty()
    );
    // No token: refused before anything is sent.
    let mut no_token = settings();
    no_token.auth = None;
    assert!(matches!(
        plan_collection_edit(&no_token, collection, &ids, Method::Put),
        Err(Error::Config(ConfigError::MissingToken))
    ));
}
