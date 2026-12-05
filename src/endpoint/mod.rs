//! Endpoints: pure descriptions of a request and of how to parse its response.

use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use serde::de::DeserializeOwned;

use crate::config::{ConfigError, Settings};
use crate::error::{Error, excerpt, from_status};
use crate::transport::{Body, HttpRequest, Method, RawResponse};

/// Characters escaped in a path segment (RFC 3986 `pchar` complement).
const PATH_SEGMENT: &AsciiSet = &CONTROLS
    .add(b' ')
    .add(b'"')
    .add(b'#')
    .add(b'%')
    .add(b'/')
    .add(b'<')
    .add(b'>')
    .add(b'?')
    .add(b'`')
    .add(b'{')
    .add(b'}')
    .add(b'\\')
    .add(b'^')
    .add(b'|')
    .add(b'[')
    .add(b']');

/// Characters escaped in a query key or value. `+` is escaped because
/// MusicBrainz reads it as a space separator; callers that need a literal
/// separator use [`QueryWriter::pair_joined`].
const QUERY: &AsciiSet = &PATH_SEGMENT.add(b'&').add(b'=').add(b'+').add(b';');

/// Writes path segments, each one percent-encoded.
#[derive(Debug, Default)]
pub struct PathWriter {
    buf: String,
}

impl PathWriter {
    /// Appends one segment. `/` and every reserved character are encoded.
    pub fn segment(&mut self, segment: &str) -> &mut Self {
        self.buf.push('/');
        self.buf.extend(utf8_percent_encode(segment, PATH_SEGMENT));
        self
    }

    fn finish(self) -> String {
        self.buf
    }
}

/// Writes query pairs, each key and value percent-encoded.
#[derive(Debug, Default)]
pub struct QueryWriter {
    buf: String,
}

impl QueryWriter {
    fn sep(&mut self) {
        self.buf.push(if self.buf.is_empty() { '?' } else { '&' });
    }

    /// Appends `key=value`.
    pub fn pair(&mut self, key: &str, value: &str) -> &mut Self {
        self.sep();
        self.buf.extend(utf8_percent_encode(key, QUERY));
        self.buf.push('=');
        self.buf.extend(utf8_percent_encode(value, QUERY));
        self
    }

    /// Appends `key=v1<sep>v2…`, each value encoded and the separator
    /// (`+` for includes, `|` for filters) written literally.
    pub fn pair_joined<'a>(
        &mut self,
        key: &str,
        sep: char,
        values: impl IntoIterator<Item = &'a str>,
    ) -> &mut Self {
        self.sep();
        self.buf.extend(utf8_percent_encode(key, QUERY));
        self.buf.push('=');
        for (i, v) in values.into_iter().enumerate() {
            if i > 0 {
                self.buf.push(sep);
            }
            self.buf.extend(utf8_percent_encode(v, QUERY));
        }
        self
    }

    fn finish(self) -> String {
        self.buf
    }
}

/// Whether a request needs the OAuth token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum AuthRequirement {
    /// Public request; no `Authorization` header is sent.
    None,
    /// Private data or submission; fails before sending without a token.
    Required,
}

/// Format requested from the server (`fmt=` and `Accept`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResponseFormat {
    /// `application/json`.
    Json,
    /// `text/plain` (only `genre/all`).
    Text,
}

/// A request to the web service and the parsing of its response.
///
/// Endpoint values are immutable: executing one never modifies it, so the
/// same endpoint can be executed again.
///
/// # Your own endpoints
///
/// The trait is open: a request the crate does not cover yet can be written
/// as an `Endpoint` and run with `execute`, through the same rate limiter,
/// retries and checks as every other request. Within 1.x, a method added to
/// this trait always has a default, so an implementation keeps compiling.
pub trait Endpoint {
    /// Parsed result.
    type Output;

    /// HTTP method. Default `GET`.
    fn method(&self) -> Method {
        Method::Get
    }

    /// Path below `/ws/2`.
    fn path(&self, out: &mut PathWriter);

    /// Query parameters (`fmt` is added automatically).
    fn query(&self, out: &mut QueryWriter);

    /// Request body (submissions only).
    fn body(&self) -> Option<Body> {
        None
    }

    /// Whether this request is a submission. A submission carries the
    /// `client` parameter MusicBrainz requires, taken from the User-Agent
    /// ([`UserAgent::submission_client`](crate::config::UserAgent::submission_client)).
    /// Default: `false`.
    fn submission(&self) -> bool {
        false
    }

    /// Authentication requirement. Default: none.
    fn auth(&self) -> AuthRequirement {
        AuthRequirement::None
    }

    /// Response format. Default JSON.
    fn format(&self) -> ResponseFormat {
        ResponseFormat::Json
    }

    /// Local checks run before anything is sent (include dependencies, filters…).
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] when the request is inconsistent.
    fn validate(&self) -> Result<(), Error> {
        Ok(())
    }

    /// Parses the response. Implementations look at the status first.
    ///
    /// # Errors
    ///
    /// Any [`Error`] derived from the status or the body.
    fn parse(&self, resp: RawResponse) -> Result<Self::Output, Error>;
}

/// Parses a JSON response: non-2xx statuses become errors without looking
/// for a success body; decoding errors carry the exact JSON path.
///
/// # Errors
///
/// [`Error`] from the status, or [`Error::Decode`].
pub fn parse_json<T: DeserializeOwned>(resp: &RawResponse) -> Result<T, Error> {
    check_status(resp)?;
    decode(&resp.body)
}

/// A non-2xx status as an error, never looking for a success body.
pub(crate) fn check_status(resp: &RawResponse) -> Result<(), Error> {
    if (200..300).contains(&resp.status) {
        Ok(())
    } else {
        Err(from_status(resp))
    }
}

/// Decodes a JSON body; an error carries the JSON path where it occurred.
pub(crate) fn decode<T: DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    let de = &mut serde_json::Deserializer::from_slice(body);
    serde_path_to_error::deserialize(de)
        .map_err(|e| decode_error(e.path().to_string(), body, e.into_inner()))
}

/// Decodes a value taken out of the body at `prefix` (e.g. `works` or
/// `recordings[3]`); an error carries the full JSON path.
pub(crate) fn decode_value<T: DeserializeOwned>(
    value: serde_json::Value,
    prefix: &str,
    body: &[u8],
) -> Result<T, Error> {
    serde_path_to_error::deserialize(value).map_err(|e| {
        decode_error(
            join_path(prefix, &e.path().to_string()),
            body,
            e.into_inner(),
        )
    })
}

/// [`Error::Decode`] for `body`, at `path`.
pub(crate) fn decode_error(path: String, body: &[u8], source: serde_json::Error) -> Error {
    Error::Decode {
        path,
        body_excerpt: excerpt(body),
        source,
    }
}

/// `prefix` followed by the inner path, which is `.` for the root.
fn join_path(prefix: &str, inner: &str) -> String {
    if inner == "." || inner.is_empty() {
        prefix.to_owned()
    } else if inner.starts_with('[') {
        format!("{prefix}{inner}")
    } else {
        format!("{prefix}.{inner}")
    }
}

/// The token source of an endpoint's requests, if it needs one.
pub(crate) fn auth_of<E: Endpoint + ?Sized>(
    settings: &Settings,
    ep: &E,
) -> Option<crate::auth::Auth> {
    (ep.auth() == AuthRequirement::Required)
        .then(|| settings.auth.clone())
        .flatten()
}

/// Builds the HTTP request of an endpoint, without its `Authorization`
/// header (see [`auth_of`]).
pub(crate) fn build_request<E: Endpoint + ?Sized>(
    settings: &Settings,
    ep: &E,
) -> Result<HttpRequest, Error> {
    ep.validate()?;
    let mut path = PathWriter::default();
    ep.path(&mut path);
    let user_agent = settings
        .user_agent
        .as_ref()
        .ok_or(ConfigError::InvalidUserAgent {
            reason: "missing".to_owned(),
        })?;
    let mut query = QueryWriter::default();
    ep.query(&mut query);
    if ep.submission() {
        query.pair("client", user_agent.submission_client());
    }
    let (fmt, accept) = match ep.format() {
        ResponseFormat::Json => ("json", "application/json"),
        ResponseFormat::Text => ("txt", "text/plain"),
    };
    query.pair("fmt", fmt);
    let url = format!(
        "{}{}{}",
        settings.base_url.ws_root(),
        path.finish(),
        query.finish()
    );
    let mut headers = vec![
        ("user-agent", user_agent.as_str().to_owned()),
        ("accept", accept.to_owned()),
    ];
    if ep.auth() == AuthRequirement::Required {
        // The token itself is asked for just before sending (`Call`).
        if settings.auth.is_none() {
            return Err(ConfigError::MissingToken.into());
        }
        if !settings.base_url.is_https() {
            return Err(ConfigError::InsecureAuthentication.into());
        }
    }
    let body = ep.body();
    if let Some(b) = &body {
        headers.push(("content-type", b.content_type.to_owned()));
    }
    Ok(HttpRequest {
        method: ep.method(),
        url,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn segments_and_queries_are_always_encoded() {
        let mut p = PathWriter::default();
        p.segment("url").segment("a/b?c#d");
        assert_eq!(p.finish(), "/url/a%2Fb%3Fc%23d");

        let mut q = QueryWriter::default();
        // An URL that itself contains escaped parameters is escaped again.
        q.pair("resource", "https://x.org/?a=1&b=%20").pair_joined(
            "inc",
            '+',
            ["aliases", "url-rels"],
        );
        assert_eq!(
            q.finish(),
            "?resource=https:%2F%2Fx.org%2F%3Fa%3D1%26b%3D%2520&inc=aliases+url-rels"
        );
    }

    #[test]
    fn non_success_is_never_decoded_as_success() {
        let resp = RawResponse::new(404, crate::transport::Headers::new(), b"{}".to_vec());
        assert!(
            parse_json::<serde_json::Value>(&resp)
                .unwrap_err()
                .is_not_found()
        );
    }

    #[test]
    fn decode_errors_carry_the_path() {
        #[derive(serde::Deserialize, Debug)]
        struct T {
            #[expect(dead_code, reason = "decoded only")]
            a: Vec<u8>,
        }
        let resp = RawResponse::new(
            200,
            crate::transport::Headers::new(),
            br#"{"a":[1,"x"]}"#.to_vec(),
        );
        match parse_json::<T>(&resp).unwrap_err() {
            Error::Decode { path, .. } => assert_eq!(path, "a[1]"),
            other => unreachable!("{other:?}"),
        }
    }

    #[test]
    fn inner_paths_join_their_prefix() {
        assert_eq!(join_path("works", "."), "works");
        assert_eq!(join_path("works", "[2].title"), "works[2].title");
        assert_eq!(join_path("works[2]", "title"), "works[2].title");
        let err = decode_value::<Vec<u8>>(serde_json::json!([1, "x"]), "list", b"{}").unwrap_err();
        match err {
            Error::Decode { path, .. } => assert_eq!(path, "list[1]"),
            other => unreachable!("{other:?}"),
        }
    }
}
