//! Lookup of URLs by their text: `GET /ws/2/url?resource=…&resource=…`.
//!
//! Up to 100 `resource` parameters per request. With one URL the server
//! answers the URL object, or 404 when it is unknown; with several, a list
//! where the unknown ones are left out. Both become a list here, so the
//! caller never deals with the difference.

use std::fmt;
use std::ops::Range;

use serde::Deserialize;

use super::include::{IncSet, UrlInc};
use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter, check_status, decode};
use crate::error::Error;
use crate::model::Url;
use crate::transport::RawResponse;

/// Most `resource` parameters in one request.
pub const MAX_URLS_PER_REQUEST: usize = 100;

/// Lookup of at most [`MAX_URLS_PER_REQUEST`] URLs. A pure, immutable value.
#[derive(Clone)]
pub struct UrlLookup {
    resources: Vec<String>,
    inc: IncSet,
}

impl UrlLookup {
    /// Lookup of these URLs (checked before sending: 1 to 100, none empty).
    #[must_use]
    pub fn new(resources: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            resources: resources.into_iter().map(Into::into).collect(),
            inc: IncSet::default(),
        }
    }

    /// Adds an include (relationships).
    #[must_use]
    pub fn with(mut self, inc: impl Into<UrlInc>) -> Self {
        self.inc.insert(inc.into());
        self
    }
}

impl fmt::Debug for UrlLookup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UrlLookup")
            .field("resources", &self.resources.len())
            .field("inc", &self.inc.names().collect::<Vec<_>>())
            .finish()
    }
}

impl UrlLookup {
    /// Number of URLs looked up by this request.
    pub(crate) fn len(&self) -> usize {
        self.resources.len()
    }
}

/// What became of a URL lookup sent in several requests, from
/// `by_urls(…).send_partial()`.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct UrlsOutcome {
    /// The URLs found by the requests that succeeded, in request order.
    /// Unknown URLs are left out, as with `send()`.
    pub urls: Vec<Url>,
    /// Requests that failed: the positions of their URLs in the list
    /// given, and the error.
    pub failed: Vec<(Range<usize>, Error)>,
}

impl UrlsOutcome {
    /// Whether every request succeeded.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.failed.is_empty()
    }

    pub(crate) fn record(&mut self, range: Range<usize>, result: Result<Vec<Url>, Error>) {
        match result {
            Ok(urls) => self.urls.extend(urls),
            Err(e) => self.failed.push((range, e)),
        }
    }
}

/// `{"urls": [...]}`, the answer for several URLs.
#[derive(Deserialize)]
struct UrlList {
    #[serde(default)]
    urls: Vec<Url>,
}

impl Endpoint for UrlLookup {
    type Output = Vec<Url>;

    fn path(&self, out: &mut PathWriter) {
        out.segment("url");
    }

    fn query(&self, out: &mut QueryWriter) {
        // Encoded like any value: a URL holding escaped characters is
        // escaped again, as the API requires.
        for resource in &self.resources {
            out.pair("resource", resource);
        }
        if !self.inc.is_empty() {
            out.pair_joined("inc", '+', self.inc.names());
        }
    }

    fn validate(&self) -> Result<(), Error> {
        let invalid = |reason: String| {
            Err(Error::InvalidInput {
                what: crate::error::InputKind::UrlLookup,
                reason,
            })
        };
        if self.resources.is_empty() || self.resources.len() > MAX_URLS_PER_REQUEST {
            return invalid(format!(
                "{} URLs; 1 to {MAX_URLS_PER_REQUEST} per request",
                self.resources.len()
            ));
        }
        if self.resources.iter().any(|r| r.trim().is_empty()) {
            return invalid("empty URL".to_owned());
        }
        Ok(())
    }

    fn auth(&self) -> AuthRequirement {
        AuthRequirement::None
    }

    fn parse(&self, resp: RawResponse) -> Result<Vec<Url>, Error> {
        if resp.status == 404 && self.resources.len() == 1 {
            return Ok(Vec::new());
        }
        check_status(&resp)?;
        if self.resources.len() == 1 {
            Ok(vec![decode::<Url>(&resp.body)?])
        } else {
            Ok(decode::<UrlList>(&resp.body)?.urls)
        }
    }
}

/// Builder returned by `client.by_urls(…)`; `send()` or `send_partial()`
/// executes it, in as many requests of 100 URLs as needed.
#[derive(Debug)]
#[must_use = "a lookup does nothing until `send()` is called"]
pub struct ByUrlsBuilder<'c, C> {
    pub(crate) client: &'c C,
    pub(crate) resources: Vec<String>,
    pub(crate) inc: Vec<UrlInc>,
}

impl<C> ByUrlsBuilder<'_, C> {
    /// Adds an include (relationships).
    pub fn with(mut self, inc: impl Into<UrlInc>) -> Self {
        self.inc.push(inc.into());
        self
    }

    /// The requests that `send()` executes, in order.
    #[must_use]
    pub fn endpoints(&self) -> Vec<UrlLookup> {
        self.resources
            .chunks(MAX_URLS_PER_REQUEST)
            .map(|chunk| {
                self.inc
                    .iter()
                    .fold(UrlLookup::new(chunk.iter().cloned()), |ep, inc| {
                        ep.with(*inc)
                    })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;
    use crate::config::{Contact, Settings, UserAgent};
    use crate::endpoint::build_request;
    use crate::query::Rel;
    use crate::transport::Headers;

    fn settings() -> Settings {
        Settings {
            user_agent: Some(UserAgent::new("T", "1", Contact::email("t@e.org")).unwrap()),
            ..Settings::default()
        }
    }

    #[test]
    fn url_is_escaped_again_and_includes_follow() {
        let ep = UrlLookup::new(["https://example.org/a?b=c%20d&e"]).with(Rel::Artist);
        assert_eq!(
            build_request(&settings(), &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/url?resource=https:%2F%2Fexample.org%2Fa%3Fb%3Dc%2520d%26e&inc=artist-rels&fmt=json"
        );
        let two = UrlLookup::new(["https://a.org/", "https://b.org/"]);
        assert_eq!(
            build_request(&settings(), &two).unwrap().url,
            "https://musicbrainz.org/ws/2/url?resource=https:%2F%2Fa.org%2F&resource=https:%2F%2Fb.org%2F&fmt=json"
        );
    }

    #[test]
    fn bounds_are_checked() {
        let none = UrlLookup::new(Vec::<String>::new());
        assert!(build_request(&settings(), &none).is_err());
        let many = UrlLookup::new((0..=100).map(|i| format!("https://e.org/{i}")));
        assert!(build_request(&settings(), &many).is_err());
        let blank = UrlLookup::new(["https://e.org/", " "]);
        assert!(build_request(&settings(), &blank).is_err());
    }

    #[test]
    fn one_url_is_an_object_several_a_list() {
        let one = UrlLookup::new(["https://www.nirvana.com/"]);
        let body = br#"{"id": "00000000-0000-4000-8000-000000000008",
                        "resource": "https://www.nirvana.com/"}"#;
        let urls = one
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!(urls[0].resource, "https://www.nirvana.com/");
        // Unknown single URL: empty, not an error.
        let unknown = one
            .parse(RawResponse::new(404, Headers::new(), b"{}".to_vec()))
            .unwrap();
        assert_eq!(unknown.len(), 0);
        let two = UrlLookup::new(["https://www.nirvana.com/", "https://unknown.example/"]);
        let body = br#"{"url-count": 1, "url-offset": 0, "urls": [
            {"id": "00000000-0000-4000-8000-000000000008", "resource": "https://www.nirvana.com/"}]}"#;
        let urls = two
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!(urls.len(), 1);
        // With several URLs, a 404 is a real error.
        assert!(
            two.parse(RawResponse::new(404, Headers::new(), Vec::new()))
                .unwrap_err()
                .is_not_found()
        );
    }

    #[test]
    fn builder_splits_by_100() {
        let b = ByUrlsBuilder {
            client: &(),
            resources: (0..250).map(|i| format!("https://e.org/{i}")).collect(),
            inc: vec![UrlInc::from(Rel::Artist)],
        };
        let eps = b.endpoints();
        let sizes: Vec<_> = eps.iter().map(|e| e.resources.len()).collect();
        assert_eq!(sizes, [100, 100, 50]);
        assert!(eps.iter().all(|e| e.inc.contains("artist-rels")));
    }
}
