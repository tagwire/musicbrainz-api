//! Submissions and OAuth renewal (`submit`, `oauth`): any text in a
//! submission body gives well-formed XML that reads it back, any response
//! to a submission parses without a panic, and so does any answer of the
//! token endpoint during a renewal. Whatever the token endpoint answers
//! (well-formed token responses with any `expires_in` included), a request
//! renews the token at most once: never in a loop until its deadline.
#![no_main]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, SystemTime};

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
    /// Answer a well-formed token response with this lifetime instead of
    /// `body`: raw bytes would almost never be one.
    token_lifetime: Option<Option<u64>>,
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

/// The token endpoint answers with the fuzzed response, and counts the
/// renewals; the web service answers with an empty success.
struct TokenEndpoint<'a> {
    input: &'a Input,
    renewals: &'a AtomicUsize,
}

impl BlockingTransport for TokenEndpoint<'_> {
    fn send(
        &self,
        req: HttpRequest,
        _: &Timeouts,
        _: usize,
    ) -> Result<RawResponse, TransportError> {
        if req.url.contains("/oauth2/token") {
            self.renewals.fetch_add(1, Ordering::Relaxed);
            let headers: Headers = [("content-type", "application/json")].into_iter().collect();
            let body = match self.input.token_lifetime {
                Some(lifetime) => {
                    let expires_in =
                        lifetime.map_or(String::new(), |s| format!(r#","expires_in":{s}"#));
                    format!(r#"{{"access_token":"meba_a2","token_type":"Bearer"{expires_in}}}"#)
                        .into_bytes()
                }
                None => self.input.body.clone(),
            };
            Ok(RawResponse::new(self.input.status, headers, body))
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
    let renewals = AtomicUsize::new(0);
    let client = musicbrainz_api::ClientBuilder::blocking()
        .user_agent(
            UserAgent::new("Fuzz", "1.0", Contact::email("fuzz@example.org")).expect("valid"),
        )
        .throttle(Throttle::disabled())
        .i_have_permission_to_exceed_rate_limit()
        .refreshing_token(token)
        // Short: a renewal loop would otherwise last the default 120 s.
        .deadline(Duration::from_secs(2))
        .transport(TokenEndpoint {
            input: &input,
            renewals: &renewals,
        })
        .build()
        .expect("valid settings");
    for call in 1..=2 {
        let _ = client.submit(&TagVotes::new().upvote(artist, ["rock"]));
        let done = renewals.load(Ordering::Relaxed);
        assert!(
            done <= call,
            "{done} renewals after {call} requests: {:?}",
            input.token_lifetime
        );
    }
});
