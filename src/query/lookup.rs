//! Lookup by MBID: `GET /ws/2/<entity>/<mbid>?inc=…`.

use std::fmt;

use super::include::{Entity, IncSet};
use crate::endpoint::{AuthRequirement, Endpoint, PathWriter, QueryWriter, parse_json};
use crate::error::Error;
use crate::ids::Mbid;
use crate::transport::RawResponse;

/// Lookup of one entity by MBID. A pure, immutable value.
///
/// Note: entities linked through sub-query includes are capped at 25 by the
/// API; use a browse request to get them all.
pub struct Lookup<E: Entity> {
    id: Mbid<E>,
    inc: IncSet,
}

impl<E: Entity> Lookup<E> {
    /// Lookup without includes.
    #[must_use]
    pub fn new(id: Mbid<E>) -> Self {
        Self {
            id,
            inc: IncSet::default(),
        }
    }

    /// Adds an include.
    #[must_use]
    pub fn with(mut self, inc: impl Into<E::LookupInc>) -> Self {
        self.inc.insert(inc.into());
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
        }
    }
}

impl<E: Entity> fmt::Debug for Lookup<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Lookup")
            .field("entity", &E::PATH)
            .field("id", &self.id)
            .field("inc", &self.inc.names().collect::<Vec<_>>())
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
