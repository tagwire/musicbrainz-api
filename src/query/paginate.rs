//! Pagination without I/O (02-architecture.md §3.7).
//!
//! The next page is derived from the previous response: the offset always
//! advances by the number of items **received**, never by `limit`, because a
//! page of releases may hold fewer items than requested (500-track cap).
//! Iteration stops when the offset reaches `count`, or on an empty page
//! (guard against an endless loop if the server misbehaves).

use super::browse::{Browsable, Browse, Page};
use super::genres::AllGenres;
use super::search::{Scored, Search, Searchable};
use crate::endpoint::Endpoint;

/// An endpoint that returns pages and can be re-issued at another offset.
///
/// Like [`Endpoint`], the trait is open, and a method added within 1.x
/// always has a default.
pub trait PagedEndpoint: Endpoint<Output = Page<Self::Item>> + Clone {
    /// Type of the items.
    type Item;
    /// Offset of this request.
    fn current_offset(&self) -> u32;
    /// The same request at `offset`.
    #[must_use]
    fn at_offset(&self, offset: u32) -> Self;
}

impl<E: Browsable> PagedEndpoint for Browse<E> {
    type Item = E;

    fn current_offset(&self) -> u32 {
        Browse::current_offset(self)
    }

    fn at_offset(&self, offset: u32) -> Self {
        self.clone().offset(offset)
    }
}

impl<E: Searchable> PagedEndpoint for Search<E> {
    type Item = Scored<E>;

    fn current_offset(&self) -> u32 {
        Search::current_offset(self)
    }

    fn at_offset(&self, offset: u32) -> Self {
        self.clone().offset(offset)
    }
}

impl PagedEndpoint for AllGenres {
    type Item = crate::model::Genre;

    fn current_offset(&self) -> u32 {
        AllGenres::current_offset(self)
    }

    fn at_offset(&self, offset: u32) -> Self {
        self.clone().offset(offset)
    }
}

/// Pure pagination state: which request comes next.
#[derive(Debug, Clone)]
pub(crate) struct Paginator<P> {
    next: Option<P>,
}

impl<P: PagedEndpoint> Paginator<P> {
    pub(crate) const fn new(first: P) -> Self {
        Self { next: Some(first) }
    }

    /// The next request to send, if any.
    pub(crate) fn take(&mut self) -> Option<P> {
        self.next.take()
    }

    /// Records the page received for `sent`.
    pub(crate) fn advance(&mut self, sent: &P, page: &Page<P::Item>) {
        let received = u32::try_from(page.items.len()).unwrap_or(u32::MAX);
        if received == 0 {
            return;
        }
        let offset = sent.current_offset().saturating_add(received);
        if offset < page.count {
            self.next = Some(sent.at_offset(offset));
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::ids::Mbid;
    use crate::model::{Artist, Release};

    fn page(count: u32, offset: u32, n: usize) -> Page<Release> {
        let item: Release = serde_json::from_str(
            r#"{"id": "a146429a-cedc-3ab0-9e41-1aaf5f6cdc2d", "title": "Nevermind"}"#,
        )
        .unwrap();
        Page {
            count,
            offset,
            items: vec![item; n],
            created: None,
        }
    }

    fn first() -> Browse<Release> {
        let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
        Browse::by(nirvana)
    }

    #[test]
    fn advances_by_items_received_not_by_limit() {
        // 100 requested, but the 500-track cap returns 37, then 40, then 23.
        let mut p = Paginator::new(first());
        let mut offsets = vec![];
        for n in [37, 40, 23] {
            let sent = p.take().unwrap();
            offsets.push(sent.current_offset());
            p.advance(&sent, &page(100, sent.current_offset(), n));
        }
        assert_eq!(offsets, [0, 37, 77]);
        assert!(p.take().is_none(), "offset 100 reached count 100");
    }

    #[test]
    fn stops_on_an_empty_page() {
        let mut p = Paginator::new(first());
        let sent = p.take().unwrap();
        p.advance(&sent, &page(1_000, 0, 0));
        assert!(p.take().is_none());
    }

    proptest::proptest! {
        /// The pages cover exactly `count` items, whatever their sizes.
        #[test]
        fn pages_sum_to_count(count in 0u32..2_000, sizes in proptest::collection::vec(1usize..=100, 1..100)) {
            let mut p = Paginator::new(first());
            let mut total = 0u32;
            let mut i = 0;
            while let Some(sent) = p.take() {
                let remaining = count - sent.current_offset();
                let n = sizes[i % sizes.len()].min(remaining as usize);
                total += n as u32;
                p.advance(&sent, &page(count, sent.current_offset(), n));
                i += 1;
                proptest::prop_assert!(i <= 2_001);
            }
            proptest::prop_assert_eq!(total, count);
        }
    }
}
