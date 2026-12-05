//! Lookups by a standard code: `GET /ws/2/isrc/<isrc>`, `/iswc/<iswc>`.
//!
//! No limit, no pagination: every recording (or work) holding the code.

use std::fmt;

use serde::Deserialize;

use super::include::{IncSet, Include, RecordingInc, WorkInc};
use crate::endpoint::{
    AuthRequirement, Endpoint, PathWriter, QueryWriter, check_status, decode, decode_value,
};
use crate::error::Error;
use crate::ids::{Isrc, Iswc};
use crate::model::{Recording, Work};
use crate::transport::RawResponse;

mod sealed {
    pub trait Sealed {}
}

/// A standard code that MusicBrainz can look up. Sealed.
pub trait LookupCode: sealed::Sealed + Copy + fmt::Display + Send + Sync + 'static {
    /// Path segment, e.g. `"isrc"`.
    const PATH: &'static str;
    /// Key of the result list, e.g. `"recordings"`.
    const LIST_KEY: &'static str;
    /// Includes accepted (those of the result's lookup).
    type Inc: Include;
    /// What the code identifies.
    type Item: serde::de::DeserializeOwned;
}

impl sealed::Sealed for Isrc {}
impl LookupCode for Isrc {
    const PATH: &'static str = "isrc";
    const LIST_KEY: &'static str = "recordings";
    type Inc = RecordingInc;
    type Item = Recording;
}

impl sealed::Sealed for Iswc {}
impl LookupCode for Iswc {
    const PATH: &'static str = "iswc";
    const LIST_KEY: &'static str = "works";
    type Inc = WorkInc;
    type Item = Work;
}

/// Any JSON object: the result list is taken out by key.
#[derive(Deserialize)]
struct Envelope {
    #[serde(flatten)]
    rest: serde_json::Map<String, serde_json::Value>,
}

/// Lookup by code. A pure, immutable value.
#[derive(Clone)]
pub struct ByCode<K: LookupCode> {
    code: K,
    inc: IncSet,
}

impl<K: LookupCode> ByCode<K> {
    /// Lookup without includes.
    #[must_use]
    pub fn new(code: K) -> Self {
        Self {
            code,
            inc: IncSet::default(),
        }
    }

    /// Adds an include.
    #[must_use]
    pub fn with(mut self, inc: impl Into<K::Inc>) -> Self {
        self.inc.insert(inc.into());
        self
    }
}

impl<K: LookupCode> fmt::Debug for ByCode<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ByCode")
            .field("code", &self.code.to_string())
            .field("inc", &self.inc.names().collect::<Vec<_>>())
            .finish()
    }
}

impl<K: LookupCode> Endpoint for ByCode<K> {
    type Output = Vec<K::Item>;

    fn path(&self, out: &mut PathWriter) {
        out.segment(K::PATH).segment(&self.code.to_string());
    }

    fn query(&self, out: &mut QueryWriter) {
        if !self.inc.is_empty() {
            out.pair_joined("inc", '+', self.inc.names());
        }
    }

    fn validate(&self) -> Result<(), Error> {
        // Sub-query includes (`releases`…) have no dependency of their own
        // here; `media` and `isrcs` keep theirs.
        self.inc
            .check(&[super::include::rule("media", &["releases"])])
    }

    fn auth(&self) -> AuthRequirement {
        if self.inc.requires_auth() {
            AuthRequirement::Required
        } else {
            AuthRequirement::None
        }
    }

    /// The list under `recordings` (or `works`). A 404 means that no
    /// object holds the code: an empty list, not an error.
    fn parse(&self, resp: RawResponse) -> Result<Vec<K::Item>, Error> {
        if resp.status == 404 {
            return Ok(Vec::new());
        }
        check_status(&resp)?;
        let mut envelope: Envelope = decode(&resp.body)?;
        let list = envelope
            .rest
            .remove(K::LIST_KEY)
            .unwrap_or(serde_json::Value::Array(Vec::new()));
        decode_value(list, K::LIST_KEY, &resp.body)
    }
}

/// Builder returned by `client.by_isrc(…)` or `client.by_iswc(…)`;
/// `send()` executes it.
#[derive(Debug)]
#[must_use = "a lookup does nothing until `send()` is called"]
pub struct ByCodeBuilder<'c, C, K: LookupCode> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: ByCode<K>,
}

impl<C, K: LookupCode> ByCodeBuilder<'_, C, K> {
    /// Adds an include.
    pub fn with(mut self, inc: impl Into<K::Inc>) -> Self {
        self.endpoint = self.endpoint.with(inc);
        self
    }

    /// The pure endpoint value, for advanced use and tests.
    #[must_use]
    pub fn endpoint(self) -> ByCode<K> {
        self.endpoint
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;
    use crate::config::{Contact, Settings, UserAgent};
    use crate::endpoint::build_request;
    use crate::transport::Headers;

    fn settings() -> Settings {
        Settings {
            user_agent: Some(UserAgent::new("T", "1", Contact::email("t@e.org")).unwrap()),
            ..Settings::default()
        }
    }

    #[test]
    fn urls() {
        let isrc: Isrc = "USGF19942501".parse().unwrap();
        let ep = ByCode::new(isrc)
            .with(RecordingInc::Releases)
            .with(RecordingInc::ArtistCredits);
        assert_eq!(
            build_request(&settings(), &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/isrc/USGF19942501?inc=releases+artist-credits&fmt=json"
        );
        let work_code: Iswc = "T0104757278".parse().unwrap();
        assert_eq!(
            build_request(&settings(), &ByCode::new(work_code))
                .unwrap()
                .url,
            "https://musicbrainz.org/ws/2/iswc/T-010.475.727-8?fmt=json"
        );
        // `media` needs `releases`.
        let bad = ByCode::new(isrc).with(RecordingInc::Media);
        assert!(build_request(&settings(), &bad).is_err());
    }

    #[test]
    fn parses_lists_and_404_as_empty() {
        let isrc: Isrc = "USGF19942501".parse().unwrap();
        let ep = ByCode::new(isrc);
        let body = br#"{"isrc": "USGF19942501", "recordings": [
            {"id": "5fb524f1-8cc8-4c04-a921-e34c0a911ea7", "title": "Smells Like Teen Spirit",
             "length": 301920, "video": false, "disambiguation": ""}]}"#;
        let found = ep
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!(found[0].title, "Smells Like Teen Spirit");
        let none = ep
            .parse(RawResponse::new(404, Headers::new(), b"{}".to_vec()))
            .unwrap();
        assert_eq!(none.len(), 0);
        let work_code: Iswc = "T0104757278".parse().unwrap();
        let works = ByCode::new(work_code)
            .parse(RawResponse::new(
                200,
                Headers::new(),
                br#"{"work-count": 1, "work-offset": 0, "works": [
                    {"id": "9840e142-269d-3fa3-9805-041a9235c18a",
                     "title": "Smells Like Teen Spirit"}]}"#
                    .to_vec(),
            ))
            .unwrap();
        assert_eq!(works.len(), 1);
        assert!(matches!(
            ep.parse(RawResponse::new(503, Headers::new(), Vec::new())),
            Err(Error::RateLimited { .. })
        ));
    }

    #[test]
    fn decode_errors_name_the_item() {
        let isrc: Isrc = "USGF19942501".parse().unwrap();
        let body = br#"{"recordings": [{"id": "5fb524f1-8cc8-4c04-a921-e34c0a911ea7",
            "title": 42}]}"#;
        match ByCode::new(isrc).parse(RawResponse::new(200, Headers::new(), body.to_vec())) {
            Err(Error::Decode { path, .. }) => assert_eq!(path, "recordings[0].title"),
            other => unreachable!("{other:?}"),
        }
    }
}
