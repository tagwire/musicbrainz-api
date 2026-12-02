//! Typed requests.

mod browse;
mod include;
mod limit;
mod lookup;

pub use browse::{Browsable, Browse, BrowseBuilder, BrowseBy, BrowseStart, Page};
pub use include::{ArtistInc, Entity, Include};
pub use limit::{InvalidLimit, Limit};
pub use lookup::Lookup;

/// Builder returned by `client.lookup(id)`; `send()` executes it.
#[derive(Debug)]
#[must_use = "a lookup does nothing until `send()` is called"]
pub struct LookupBuilder<'c, C, E: Entity> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: Lookup<E>,
}

impl<C, E: Entity> LookupBuilder<'_, C, E> {
    /// Adds an include.
    pub fn with(mut self, inc: impl Into<E::LookupInc>) -> Self {
        self.endpoint = self.endpoint.with(inc);
        self
    }

    /// The pure endpoint value, for advanced use and tests.
    #[must_use]
    pub fn endpoint(self) -> Lookup<E> {
        self.endpoint
    }
}
