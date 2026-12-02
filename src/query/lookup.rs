//! Lookup by MBID: `GET /ws/2/<entity>/<mbid>?inc=…`.

use std::fmt;

use super::filter::Filters;
use super::include::{Entity, IncSet};
use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter, parse_json};
use crate::error::Error;
use crate::ids::Mbid;
use crate::model::{ReleaseGroupType, ReleaseStatus};
use crate::transport::RawResponse;

/// Lookup of one entity by MBID. A pure, immutable value.
///
/// Note: entities linked through sub-query includes are capped at 25 by the
/// API; use a browse request to get them all.
pub struct Lookup<E: Entity> {
    id: Mbid<E>,
    inc: IncSet,
    filters: Filters,
}

impl<E: Entity> Lookup<E> {
    /// Lookup without includes.
    #[must_use]
    pub fn new(id: Mbid<E>) -> Self {
        Self {
            id,
            inc: IncSet::default(),
            filters: Filters::default(),
        }
    }

    /// Adds an include.
    #[must_use]
    pub fn with(mut self, inc: impl Into<E::LookupInc>) -> Self {
        self.inc.insert(inc.into());
        self
    }

    /// Keeps only the linked release groups (or releases) of this type
    /// (`type=`; repeat for several). Needs the `release-groups` or
    /// `releases` include: checked before sending.
    #[must_use]
    pub fn release_group_type(mut self, t: ReleaseGroupType) -> Self {
        self.filters.add_type(t);
        self
    }

    /// Keeps only the linked releases with this status (`status=`; repeat
    /// for several). Needs the `releases` include: checked before sending.
    #[must_use]
    pub fn release_status(mut self, s: ReleaseStatus) -> Self {
        self.filters.add_status(s);
        self
    }

    /// The MBID looked up.
    #[must_use]
    pub const fn id(&self) -> Mbid<E> {
        self.id
    }
}

impl<E: Entity> Clone for Lookup<E> {
    fn clone(&self) -> Self {
        Self {
            id: self.id,
            inc: self.inc,
            filters: self.filters.clone(),
        }
    }
}

impl<E: Entity> fmt::Debug for Lookup<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lookup")
            .field("entity", &E::PATH)
            .field("id", &self.id)
            .field("inc", &self.inc.names().collect::<Vec<_>>())
            .field("filters", &self.filters)
            .finish()
    }
}

impl<E: Entity> Endpoint for Lookup<E> {
    type Output = E;

    fn path(&self, out: &mut PathWriter) {
        out.segment(E::PATH).segment(&self.id.to_string());
    }

    fn query(&self, out: &mut QueryWriter) {
        if !self.inc.is_empty() {
            out.pair_joined("inc", '+', self.inc.names());
        }
        self.filters.write(out);
    }

    fn validate(&self) -> Result<(), Error> {
        self.inc.check(E::LOOKUP_RULES)?;
        let invalid = |reason: &str| {
            Err(Error::InvalidInput {
                what: "filters",
                reason: reason.to_owned(),
            })
        };
        if self.filters.has_type()
            && !(self.inc.contains("release-groups") || self.inc.contains("releases"))
        {
            return invalid(
                "`release_group_type` needs the `release-groups` or `releases` include",
            );
        }
        if self.filters.has_status() && !self.inc.contains("releases") {
            return invalid("`release_status` needs the `releases` include");
        }
        Ok(())
    }

    fn auth(&self) -> AuthRequirement {
        if self.inc.requires_auth() {
            AuthRequirement::Required
        } else {
            AuthRequirement::None
        }
    }

    fn parse(&self, resp: RawResponse) -> Result<E, Error> {
        parse_json(&resp)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use crate::config::{Contact, Settings, UserAgent};
    use crate::endpoint::build_request;
    use crate::model::{Artist, Release};
    use crate::query::{ArtistInc, Rel, RelLevel, ReleaseInc};

    fn settings() -> Settings {
        Settings {
            user_agent: Some(UserAgent::new("T", "1", Contact::email("t@e.org")).unwrap()),
            ..Settings::default()
        }
    }

    #[test]
    fn exact_urls_and_filter_checks() {
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        let ep = Lookup::new(nirvana)
            .with(ArtistInc::ReleaseGroups)
            .with(Rel::Url)
            .release_group_type(ReleaseGroupType::Album);
        assert_eq!(
            build_request(&settings(), &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/artist/5b11f4ce-a62d-471e-81fc-a69a8278c7da?inc=release-groups+url-rels&type=album&fmt=json"
        );
        // A filter without the include it applies to is refused before sending.
        let bad = Lookup::new(nirvana).release_status(ReleaseStatus::Official);
        assert!(build_request(&settings(), &bad).is_err());

        let cd: Mbid<Release> = "a146429a-cedc-3ab0-9e41-1aaf5f6cdc2d".parse().unwrap();
        let ep = Lookup::new(cd)
            .with(ReleaseInc::Recordings)
            .with(ReleaseInc::Isrcs)
            .with(Rel::Work)
            .with(RelLevel::Recording);
        assert_eq!(
            build_request(&settings(), &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/release/a146429a-cedc-3ab0-9e41-1aaf5f6cdc2d?inc=recordings+isrcs+work-rels+recording-level-rels&fmt=json"
        );
    }
}
