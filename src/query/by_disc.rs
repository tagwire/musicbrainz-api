//! Lookup by disc: `GET /ws/2/discid/<disc id>?toc=…&cdstubs=no&media-format=all`.
//!
//! The answer depends on what the server knows (04-modeles-donnees.md): a
//! disc with its releases, a CD stub, or — with a table of contents — the
//! releases whose track layout matches (fuzzy). The kind is told by the
//! keys present, never guessed by an untagged enum.

use serde::Deserialize;

use super::include::{Entity, IncSet, ReleaseInc};
use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter};
use crate::error::{Error, excerpt, from_status};
use crate::ids::{DiscId, Toc};
use crate::model::{CdStub, Disc, Release};
use crate::transport::RawResponse;

/// What a disc lookup found.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum DiscIdResult {
    /// The disc ID is known: the disc and the releases holding it.
    Disc(Disc),
    /// Only a CD stub holds the disc ID.
    CdStub(CdStub),
    /// Releases matching the table of contents (fuzzy, from `by_toc`, or
    /// from `by_disc_id(…).toc(…)` when the disc ID is unknown).
    Fuzzy(Vec<Release>),
    /// Nothing matches.
    NoMatch,
}

impl DiscIdResult {
    /// The releases found, whatever the kind (none for a CD stub).
    #[must_use]
    pub fn releases(&self) -> &[Release] {
        match self {
            Self::Disc(disc) => disc.releases.as_deref().unwrap_or_default(),
            Self::Fuzzy(releases) => releases,
            Self::CdStub(_) | Self::NoMatch => &[],
        }
    }
}

/// Lookup by disc ID or by table of contents. A pure, immutable value.
#[derive(Debug, Clone)]
pub struct DiscLookup {
    /// `None`: the `-` form, fuzzy search by table of contents only.
    id: Option<DiscId>,
    toc: Option<Toc>,
    cdstubs: bool,
    all_media_formats: bool,
    inc: IncSet,
}

impl DiscLookup {
    /// Lookup of a disc ID.
    #[must_use]
    pub fn by_disc_id(id: DiscId) -> Self {
        Self {
            id: Some(id),
            toc: None,
            cdstubs: true,
            all_media_formats: false,
            inc: IncSet::default(),
        }
    }

    /// Fuzzy search by table of contents only.
    #[must_use]
    pub fn by_toc(toc: Toc) -> Self {
        Self {
            id: None,
            toc: Some(toc),
            cdstubs: true,
            all_media_formats: false,
            inc: IncSet::default(),
        }
    }

    /// Table of contents: releases with a matching layout are returned
    /// when the disc ID is unknown.
    #[must_use]
    pub fn toc(mut self, toc: Toc) -> Self {
        self.toc = Some(toc);
        self
    }

    /// Whether CD stubs may be returned (default `true`).
    #[must_use]
    pub const fn cdstubs(mut self, cdstubs: bool) -> Self {
        self.cdstubs = cdstubs;
        self
    }

    /// Matches media of every format, not only CDs (`media-format=all`).
    #[must_use]
    pub const fn all_media_formats(mut self) -> Self {
        self.all_media_formats = true;
        self
    }

    /// Adds a release include.
    #[must_use]
    pub fn with(mut self, inc: impl Into<ReleaseInc>) -> Self {
        self.inc.insert(inc.into());
        self
    }
}

/// Keys that tell the kind of answer apart.
#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Probe {
    sectors: Option<serde::de::IgnoredAny>,
    release_count: Option<serde::de::IgnoredAny>,
}

/// `{"release-count": …, "releases": […]}`, the fuzzy answer.
#[derive(Deserialize)]
struct ReleaseList {
    #[serde(default)]
    releases: Vec<Release>,
}

impl Endpoint for DiscLookup {
    type Output = DiscIdResult;

    fn path(&self, out: &mut PathWriter) {
        let id = self.id.map(|id| id.to_string());
        out.segment("discid").segment(id.as_deref().unwrap_or("-"));
    }

    fn query(&self, out: &mut QueryWriter) {
        if let Some(toc) = &self.toc {
            // Spaces, encoded as `%20`: the server reads them like `+`.
            out.pair("toc", &toc.to_string());
        }
        if !self.cdstubs {
            out.pair("cdstubs", "no");
        }
        if self.all_media_formats {
            out.pair("media-format", "all");
        }
        if !self.inc.is_empty() {
            out.pair_joined("inc", '+', self.inc.names());
        }
    }

    fn validate(&self) -> Result<(), Error> {
        self.inc.check(Release::LOOKUP_RULES)
    }

    fn auth(&self) -> AuthRequirement {
        if self.inc.requires_auth() {
            AuthRequirement::Required
        } else {
            AuthRequirement::None
        }
    }

    fn parse(&self, resp: RawResponse) -> Result<DiscIdResult, Error> {
        if resp.status == 404 {
            return Ok(DiscIdResult::NoMatch);
        }
        if !(200..300).contains(&resp.status) {
            return Err(from_status(&resp));
        }
        let decode_error = |source| Error::Decode {
            path: String::new(),
            body_excerpt: excerpt(&resp.body),
            source,
        };
        let probe: Probe = serde_json::from_slice(&resp.body).map_err(decode_error)?;
        Ok(if probe.sectors.is_some() {
            DiscIdResult::Disc(serde_json::from_slice(&resp.body).map_err(decode_error)?)
        } else if probe.release_count.is_some() {
            let list: ReleaseList = serde_json::from_slice(&resp.body).map_err(decode_error)?;
            DiscIdResult::Fuzzy(list.releases)
        } else {
            DiscIdResult::CdStub(serde_json::from_slice(&resp.body).map_err(decode_error)?)
        })
    }
}

/// Builder returned by `client.by_disc_id(…)` or `client.by_toc(…)`;
/// `send()` executes it.
#[derive(Debug)]
#[must_use = "a lookup does nothing until `send()` is called"]
pub struct DiscLookupBuilder<'c, C> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: DiscLookup,
}

impl<C> DiscLookupBuilder<'_, C> {
    /// See [`DiscLookup::toc`].
    pub fn toc(mut self, toc: Toc) -> Self {
        self.endpoint = self.endpoint.toc(toc);
        self
    }

    /// See [`DiscLookup::cdstubs`].
    pub fn cdstubs(mut self, cdstubs: bool) -> Self {
        self.endpoint = self.endpoint.cdstubs(cdstubs);
        self
    }

    /// See [`DiscLookup::all_media_formats`].
    pub fn all_media_formats(mut self) -> Self {
        self.endpoint = self.endpoint.all_media_formats();
        self
    }

    /// Adds a release include.
    pub fn with(mut self, inc: impl Into<ReleaseInc>) -> Self {
        self.endpoint = self.endpoint.with(inc);
        self
    }

    /// The pure endpoint value, for advanced use and tests.
    #[must_use]
    pub fn endpoint(self) -> DiscLookup {
        self.endpoint
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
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

    const ID: &str = "2y0jFMwYQP7gb9iSUKagmoT6DIw-";

    #[test]
    fn urls() {
        let id: DiscId = ID.parse().unwrap();
        let toc: Toc = "1 2 9000 150 4000".parse().unwrap();
        let url = |ep: &DiscLookup| build_request(&settings(), ep).unwrap().url;
        assert_eq!(
            url(&DiscLookup::by_disc_id(id)),
            format!("https://musicbrainz.org/ws/2/discid/{ID}?fmt=json")
        );
        assert_eq!(
            url(&DiscLookup::by_disc_id(id)
                .toc(toc.clone())
                .cdstubs(false)
                .all_media_formats()
                .with(ReleaseInc::ArtistCredits)),
            format!(
                "https://musicbrainz.org/ws/2/discid/{ID}?toc=1%202%209000%20150%204000&cdstubs=no&media-format=all&inc=artist-credits&fmt=json"
            )
        );
        assert_eq!(
            url(&DiscLookup::by_toc(toc)),
            "https://musicbrainz.org/ws/2/discid/-?toc=1%202%209000%20150%204000&fmt=json"
        );
        // Release include rules apply.
        let bad = DiscLookup::by_disc_id(id).with(ReleaseInc::Isrcs);
        assert!(build_request(&settings(), &bad).is_err());
    }

    #[test]
    fn the_kind_follows_the_keys() {
        let ep = DiscLookup::by_disc_id(ID.parse().unwrap());
        let parse = |body: &str, status| {
            ep.parse(RawResponse::new(
                status,
                Headers::new(),
                body.as_bytes().to_vec(),
            ))
            .unwrap()
        };
        let disc = parse(
            &format!(
                r#"{{"id": "{ID}", "sectors": 9000, "offset-count": 2, "offsets": [150, 4000],
                    "releases": [{{"id": "a146429a-cedc-3ab0-9e41-1aaf5f6cdc2d",
                                   "title": "Nevermind"}}]}}"#
            ),
            200,
        );
        assert!(matches!(&disc, DiscIdResult::Disc(d) if d.sectors == 9000));
        assert_eq!(disc.releases().len(), 1);
        let fuzzy = parse(
            r#"{"release-count": 1, "release-offset": 0, "releases": [
                {"id": "a146429a-cedc-3ab0-9e41-1aaf5f6cdc2d", "title": "Nevermind"}]}"#,
            200,
        );
        assert!(matches!(&fuzzy, DiscIdResult::Fuzzy(r) if r.len() == 1));
        let stub = parse(
            &format!(
                r#"{{"id": "{ID}", "title": "T", "artist": "A", "barcode": "",
                    "disambiguation": "", "track-count": 1,
                    "tracks": [{{"title": "x", "artist": null, "length": 1000}}]}}"#
            ),
            200,
        );
        assert!(matches!(&stub, DiscIdResult::CdStub(s) if s.track_count == Some(1)));
        assert_eq!(stub.releases().len(), 0);
        assert_eq!(
            parse(r#"{"error": "Not Found"}"#, 404),
            DiscIdResult::NoMatch
        );
    }
}
