//! Submissions and OAuth renewal (`submit`, `oauth`): any text in a
//! submission body gives well-formed XML that reads it back, any response
//! to a submission parses without a panic, and so does any answer of the
//! token endpoint during a renewal.
#![no_main]

use std::time::SystemTime;

use arbitrary::Arbitrary;
use libfuzzer_sys::fuzz_target;
use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
use musicbrainz_api::config::{Throttle, Timeouts};
use musicbrainz_api::endpoint::Endpoint;
use musicbrainz_api::ids::{Gtin, Mbid};
use musicbrainz_api::model::{Artist, Release};
use musicbrainz_api::prelude::*;
use musicbrainz_api::submit::{Barcodes, TagVotes};
use musicbrainz_api::transport::{
    BlockingTransport, Headers, HttpRequest, RawResponse, TransportError,
};

#[derive(Debug, Arbitrary)]
struct Input {
    text: String,
    status: u16,
    body: Vec<u8>,
}

const ID: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

/// What an XML parser reads back: the text without the characters XML 1.0
/// forbids.
fn allowed(s: &str) -> String {
    s.chars()
        .filter(|&c| {
            matches!(c, '\t' | '\n' | '\r')
                || !(u32::from(c) < 0x20 || c == '\u{FFFE}' || c == '\u{FFFF}')
        })
        .collect()
}

/// The token endpoint answers with the fuzzed response; the web service
/// with an empty success.
struct TokenEndpoint<'a>(&'a Input);

impl BlockingTransport for TokenEndpoint<'_> {
    fn send(
        &self,
        req: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> Result<RawResponse, TransportError> {
        if req.url.contains("/oauth2/token") {
            let headers: Headers = [("content-type", "application/json")].into_iter().collect();
            Ok(RawResponse::new(
                self.0.status,
                headers,
                self.0.body.clone(),
            ))
        } else {
            Ok(RawResponse::new(200, Headers::new(), Vec::new()))
        }
    }
}

fuzz_target!(|input: Input| {
    let release: Mbid<Release> = ID.parse().expect("valid");
    let artist: Mbid<Artist> = ID.parse().expect("valid");
    let gtin: Gtin = "4006381333931".parse().expect("valid");

    // The edit note reads back from the body.
    let barcodes = Barcodes::new()
        .set(release, gtin)
        .edit_note(input.text.clone());
    let body = barcodes.body().expect("a submission has a body");
    let xml = std::str::from_utf8(&body.bytes).expect("UTF-8 body");
    let doc = roxmltree::Document::parse(xml).expect("well-formed XML");
    let note = doc
        .descendants()
        .find(|n| n.has_tag_name("edit-note"))
        .and_then(|n| n.text())
        .unwrap_or_default();
    assert_eq!(note, allowed(&input.text));

    // A tag of any text: well-formed, whatever validation says.
    let tags = TagVotes::new().upvote(artist, [input.text.as_str()]);
    if let Some(body) = tags.body() {
        let xml = std::str::from_utf8(&body.bytes).expect("UTF-8 body");
        roxmltree::Document::parse(xml).expect("well-formed XML");
    }

    // Any response to a submission.
    let resp = || RawResponse::new(input.status, Headers::new(), input.body.clone());
    let _ = barcodes.parse(resp());
    let _ = tags.parse(resp());

    // Any answer of the token endpoint to a renewal.
    let tokens = OAuthTokens::new(SecretString::new("meba_a"), SecretString::new("meba_r"))
        .with_expiry(SystemTime::UNIX_EPOCH);
    let token = RefreshingToken::new("client", SecretString::new("secret"), tokens, |_| {});
    let client = musicbrainz_api::ClientBuilder::blocking()
        .user_agent(
            UserAgent::new("Fuzz", "1.0", Contact::email("fuzz@example.org")).expect("valid"),
        )
        .throttle(Throttle::disabled())
        .i_have_permission_to_exceed_rate_limit()
        .refreshing_token(token)
        .transport(TokenEndpoint(&input))
        .build()
        .expect("valid settings");
    let _ = client.submit(&TagVotes::new().upvote(artist, ["rock"]));
});
