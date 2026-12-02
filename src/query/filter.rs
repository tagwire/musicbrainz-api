//! `type=` and `status=` filters (01-reference-api.md §3 and §5).

use crate::endpoint::QueryWriter;
use crate::model::{ReleaseGroupType, ReleaseStatus};

/// Release-group types and release statuses to keep; several values are
/// joined with `|`. Values are sent in lowercase, as the API expects.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Filters {
    types: Vec<ReleaseGroupType>,
    statuses: Vec<ReleaseStatus>,
}

impl Filters {
    pub(crate) fn add_type(&mut self, t: ReleaseGroupType) {
        if !self.types.contains(&t) {
            self.types.push(t);
        }
    }

    pub(crate) fn add_status(&mut self, s: ReleaseStatus) {
        if !self.statuses.contains(&s) {
            self.statuses.push(s);
        }
    }

    pub(crate) fn has_type(&self) -> bool {
        !self.types.is_empty()
    }

    pub(crate) fn has_status(&self) -> bool {
        !self.statuses.is_empty()
    }

    pub(crate) fn write(&self, out: &mut QueryWriter) {
        fn values<T: ToString>(items: &[T]) -> Vec<String> {
            items
                .iter()
                .map(|v| v.to_string().to_ascii_lowercase())
                .collect()
        }
        if self.has_type() {
            let v = values(&self.types);
            out.pair_joined("type", '|', v.iter().map(String::as_str));
        }
        if self.has_status() {
            let v = values(&self.statuses);
            out.pair_joined("status", '|', v.iter().map(String::as_str));
        }
    }
}
