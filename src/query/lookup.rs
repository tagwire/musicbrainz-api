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
                what: crate::error::InputKind::Filters,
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
    fn user_includes_need_a_token_before_sending() {
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        let ep = Lookup::new(nirvana)
            .with(ArtistInc::UserRatings)
            .with(ArtistInc::Tags)
            .with(ArtistInc::UserGenres)
            .with(ArtistInc::UserTags);
        assert_eq!(ep.auth(), AuthRequirement::Required);
        assert!(matches!(
            build_request(&settings(), &ep),
            Err(Error::Config(crate::config::ConfigError::MissingToken))
        ));
        let mut with_token = settings();
        with_token.auth = Some(crate::auth::Auth::fixed(crate::config::SecretString::new(
            "t",
        )));
        assert_eq!(
            build_request(&with_token, &ep).unwrap().url,
            "https://musicbrainz.org/ws/2/artist/5b11f4ce-a62d-471e-81fc-a69a8278c7da?inc=tags+user-tags+user-ratings+user-genres&fmt=json"
        );
        assert_eq!(
            Lookup::new(nirvana).with(ArtistInc::Tags).auth(),
            AuthRequirement::None
        );
    }

    #[test]
    fn release_collections_need_a_token_only_for_private_ones() {
        let release: Mbid<Release> = "b3b7e934-445b-4c68-a097-730c6a6d47e6".parse().unwrap();
        let public = Lookup::new(release).with(ReleaseInc::Collections);
        assert_eq!(public.auth(), AuthRequirement::None);
        assert_eq!(
            build_request(&settings(), &public).unwrap().url,
            "https://musicbrainz.org/ws/2/release/b3b7e934-445b-4c68-a097-730c6a6d47e6?inc=collections&fmt=json"
        );
        let private = Lookup::new(release).with(ReleaseInc::UserCollections);
        assert_eq!(private.auth(), AuthRequirement::Required);
        assert!(matches!(
            build_request(&settings(), &private),
            Err(Error::Config(crate::config::ConfigError::MissingToken))
        ));
        let mut with_token = settings();
        with_token.auth = Some(crate::auth::Auth::fixed(crate::config::SecretString::new(
            "t",
        )));
        assert_eq!(
            build_request(&with_token, &private).unwrap().url,
            "https://musicbrainz.org/ws/2/release/b3b7e934-445b-4c68-a097-730c6a6d47e6?inc=user-collections&fmt=json"
        );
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
    /// Phase 2: the other entities, each with its own includes.
    #[test]
    fn other_entities() {
        use crate::model::{Area, Event, Genre, Instrument, Place, Series, Url, Work};
        use crate::query::{
            AreaInc, EventInc, GenreInc, InstrumentInc, PlaceInc, SeriesInc, UrlInc, WorkInc,
        };
        const ID: &str = "00000000-0000-4000-8000-000000000001";
        fn url<E: crate::query::Entity>(ep: &Lookup<E>) -> String {
            build_request(&settings(), ep).unwrap().url
        }
        let base = "https://musicbrainz.org/ws/2";
        let area: Mbid<Area> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(area).with(AreaInc::Aliases).with(Rel::Area)),
            format!("{base}/area/{ID}?inc=aliases+area-rels&fmt=json")
        );
        let event: Mbid<Event> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(event).with(Rel::Place).with(Rel::Artist)),
            format!("{base}/event/{ID}?inc=artist-rels+place-rels&fmt=json")
        );
        let genre: Mbid<Genre> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(genre).with(GenreInc::Aliases)),
            format!("{base}/genre/{ID}?inc=aliases&fmt=json")
        );
        let instrument: Mbid<Instrument> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(instrument)),
            format!("{base}/instrument/{ID}?fmt=json")
        );
        let place: Mbid<Place> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(place).with(PlaceInc::Aliases)),
            format!("{base}/place/{ID}?inc=aliases&fmt=json")
        );
        let series: Mbid<Series> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(series).with(Rel::Release)),
            format!("{base}/series/{ID}?inc=release-rels&fmt=json")
        );
        let work: Mbid<Work> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(work)
                .with(WorkInc::Aliases)
                .with(Rel::Recording)),
            format!("{base}/work/{ID}?inc=aliases+recording-rels&fmt=json")
        );
        let link: Mbid<Url> = ID.parse().unwrap();
        assert_eq!(
            url(&Lookup::new(link).with(UrlInc::from(Rel::Artist))),
            format!("{base}/url/{ID}?inc=artist-rels&fmt=json")
        );
        // Every supplementary include builds a request.
        let all = Lookup::new(work)
            .with(WorkInc::Annotation)
            .with(WorkInc::Tags)
            .with(WorkInc::Ratings)
            .with(WorkInc::Genres);
        assert_eq!(
            url(&all),
            format!("{base}/work/{ID}?inc=annotation+tags+ratings+genres&fmt=json")
        );
        assert!(build_request(&settings(), &Lookup::new(event).with(EventInc::Ratings)).is_ok());
        assert!(build_request(&settings(), &Lookup::new(genre).with(GenreInc::Annotation)).is_ok());
        assert!(
            build_request(
                &settings(),
                &Lookup::new(instrument).with(InstrumentInc::Genres)
            )
            .is_ok()
        );
        assert!(build_request(&settings(), &Lookup::new(series).with(SeriesInc::Tags)).is_ok());
        assert!(build_request(&settings(), &Lookup::new(area).with(AreaInc::Annotation)).is_ok());
    }
}
