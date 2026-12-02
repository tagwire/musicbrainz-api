//! Every genre: `GET /ws/2/genre/all`.
//!
//! In JSON, pages of genres sorted by name, like a browse. In text
//! (`fmt=txt`), one name per line for the whole list, without pagination.

use super::browse::Page;
use super::limit::Limit;
use crate::endpoint::{Endpoint, PathWriter, QueryWriter, ResponseFormat, parse_json};
use crate::error::{Error, excerpt, from_status};
use crate::model::Genre;
use crate::transport::RawResponse;

/// One page of `genre/all`. A pure, immutable value.
#[derive(Debug, Clone, Default)]
pub struct AllGenres {
    limit: Option<Limit>,
    offset: u32,
}

impl AllGenres {
    /// The first page, at the API's default size (25).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            limit: None,
            offset: 0,
        }
    }

    /// Page size.
    #[must_use]
    pub const fn limit(mut self, limit: Limit) -> Self {
        self.limit = Some(limit);
        self
    }

    /// Offset of the first genre.
    #[must_use]
    pub const fn offset(mut self, offset: u32) -> Self {
        self.offset = offset;
        self
    }

    /// Offset of this request.
    #[must_use]
    pub const fn current_offset(&self) -> u32 {
        self.offset
    }

    /// Page size for iterators: `Limit::MAX` unless set (ADR-017).
    pub(crate) const fn for_iteration(mut self) -> Self {
        if self.limit.is_none() {
            self.limit = Some(Limit::MAX);
        }
        self
    }
}

impl Endpoint for AllGenres {
    type Output = Page<Genre>;

    fn path(&self, out: &mut PathWriter) {
        out.segment("genre").segment("all");
    }

    fn query(&self, out: &mut QueryWriter) {
        if let Some(limit) = self.limit {
            out.pair("limit", &limit.to_string());
        }
        if self.offset > 0 {
            out.pair("offset", &self.offset.to_string());
        }
    }

    fn parse(&self, resp: RawResponse) -> Result<Page<Genre>, Error> {
        parse_json(&resp)
    }
}

/// The names of every genre, in one text request. A pure value.
#[derive(Debug, Clone, Copy, Default)]
pub struct GenreNames;

impl Endpoint for GenreNames {
    type Output = Vec<String>;

    fn path(&self, out: &mut PathWriter) {
        out.segment("genre").segment("all");
    }

    fn query(&self, _out: &mut QueryWriter) {}

    fn format(&self) -> ResponseFormat {
        ResponseFormat::Text
    }

    /// One name per line (names may hold spaces), in the server's order.
    fn parse(&self, resp: RawResponse) -> Result<Vec<String>, Error> {
        if !(200..300).contains(&resp.status) {
            return Err(from_status(&resp));
        }
        let text = std::str::from_utf8(&resp.body).map_err(|e| Error::Decode {
            path: String::new(),
            body_excerpt: excerpt(&resp.body),
            source: <serde_json::Error as serde::de::Error>::custom(format!("not UTF-8: {e}")),
        })?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(str::to_owned)
            .collect())
    }
}

/// Builder returned by `client.genres()`; `send()` fetches one page,
/// `pages()` and `items()` the whole list.
#[derive(Debug)]
#[must_use = "a request does nothing until it is sent or iterated"]
pub struct GenresBuilder<'c, C> {
    pub(crate) client: &'c C,
    pub(crate) endpoint: AllGenres,
}

impl<C> GenresBuilder<'_, C> {
    /// Page size.
    pub const fn limit(mut self, limit: Limit) -> Self {
        self.endpoint = self.endpoint.limit(limit);
        self
    }

    /// Offset of the first genre.
    pub const fn offset(mut self, offset: u32) -> Self {
        self.endpoint = self.endpoint.offset(offset);
        self
    }

    /// The pure endpoint value.
    #[must_use]
    pub const fn endpoint(self) -> AllGenres {
        self.endpoint
    }
}

/// Builder returned by `client.genre_names()`; `send()` executes it.
#[derive(Debug)]
#[must_use = "a request does nothing until `send()` is called"]
pub struct GenreNamesBuilder<'c, C> {
    pub(crate) client: &'c C,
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
        let url =
            |ep: &dyn Endpoint<Output = Page<Genre>>| build_request(&settings(), ep).unwrap().url;
        assert_eq!(
            url(&AllGenres::new()),
            "https://musicbrainz.org/ws/2/genre/all?fmt=json"
        );
        assert_eq!(
            url(&AllGenres::new().limit(Limit::of::<3>()).offset(5)),
            "https://musicbrainz.org/ws/2/genre/all?limit=3&offset=5&fmt=json"
        );
        assert_eq!(
            url(&AllGenres::new().for_iteration()),
            "https://musicbrainz.org/ws/2/genre/all?limit=100&fmt=json"
        );
        let text = build_request(&settings(), &GenreNames).unwrap();
        assert_eq!(text.url, "https://musicbrainz.org/ws/2/genre/all?fmt=txt");
    }

    #[test]
    fn pages_and_names_parse() {
        // Shape recorded from the live server (keys in any order).
        let body = br#"{"genre-offset":5,"genre-count":2228,"genres":[
            {"id":"62d54c07-87f0-428c-9d4a-62129ef6fc14","disambiguation":"","name":"aboio"},
            {"name":"acholitronix","disambiguation":"","id":"c9c58bd8-bf69-428e-8c71-9e34d5916eda"}]}"#;
        let page = AllGenres::new()
            .parse(RawResponse::new(200, Headers::new(), body.to_vec()))
            .unwrap();
        assert_eq!((page.count, page.offset, page.items.len()), (2228, 5, 2));
        assert_eq!(page.items[1].name, "acholitronix");

        // No trailing newline; names hold spaces; CRLF tolerated.
        let names = GenreNames
            .parse(RawResponse::new(
                200,
                Headers::new(),
                b"2 tone\n2-step\r\nzouk love\n\nzydeco".to_vec(),
            ))
            .unwrap();
        assert_eq!(names, ["2 tone", "2-step", "zouk love", "zydeco"]);
        assert!(
            GenreNames
                .parse(RawResponse::new(200, Headers::new(), vec![0xff, 0xfe]))
                .is_err()
        );
        assert!(matches!(
            GenreNames.parse(RawResponse::new(503, Headers::new(), Vec::new())),
            Err(Error::RateLimited { .. })
        ));
    }
}
