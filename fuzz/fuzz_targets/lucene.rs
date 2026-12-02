//! Any search value is sent as one literal Lucene phrase, and building a
//! query from it never panics.
#![no_main]

use libfuzzer_sys::fuzz_target;
use musicbrainz_api::__fuzz;
use musicbrainz_api::endpoint::{Endpoint, QueryWriter};
use musicbrainz_api::query::{ArtistQuery, Search};

/// Reads back a quoted phrase; `None` if a quote would end it early.
fn unquote(s: &str) -> Option<String> {
    let inner = s.strip_prefix('"')?.strip_suffix('"')?;
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.push(chars.next()?),
            '"' => return None,
            c => out.push(c),
        }
    }
    Some(out)
}

fuzz_target!(|s: &str| {
    assert_eq!(unquote(&__fuzz::lucene_quote(s)).as_deref(), Some(s));
    let ep = Search::new(ArtistQuery::new().artist(s).not().alias(s).or().comment(s));
    let _ = ep.validate();
    ep.query(&mut QueryWriter::default());
});
