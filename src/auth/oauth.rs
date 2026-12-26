//! OAuth2 access tokens renewed with their refresh token (`oauth`).
//!
//! The renewal request is built here, without I/O, and sent by the client's
//! own transport: the pipeline ([`Call`](crate::pipeline::Call)) asks
//! [`RefreshingToken::acquire`] before each authenticated attempt, and
//! sends the renewal when told to.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::Deserialize;

use super::{TokenError, TokenSource};
use crate::config::{BaseUrl, ConfigError, SecretString, Settings};
use crate::error::server_text;
use crate::pipeline::Clock;
use crate::transport::{Body, HttpRequest, Method, RawResponse};

/// Renewal this long before the access token expires, so that a request
/// held by the rate limiter does not leave with an expired token. At most
/// half of the token's lifetime.
const RENEW_BEFORE: Duration = Duration::from_secs(60);

/// A renewed access token is used at least this long before the next
/// scheduled renewal. A lifetime of zero or of a few seconds would
/// otherwise make every request renew the token again before being sent,
/// in a loop, outside the rate limiter. A token that expires sooner is
/// renewed after the server rejects it (`401`, retried once).
const MIN_RENEW_AFTER: Duration = Duration::from_secs(10);

/// How often a request checks whether another one has finished renewing
/// the token.
pub(crate) const RENEWAL_POLL: Duration = Duration::from_millis(50);

/// The tokens of one user, as issued by the token endpoint.
///
/// Build them from what your application stored after the user signed in
/// (authorization code exchange), and store them again in the callback of
/// [`RefreshingToken::new`] each time they change.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct OAuthTokens {
    /// Bearer token sent with authenticated requests.
    pub access_token: SecretString,
    /// Token used to get a new access token.
    pub refresh_token: SecretString,
    /// When `access_token` expires; `None` when unknown, in which case it
    /// is renewed only after the server rejects it.
    pub expires_at: Option<SystemTime>,
}

impl OAuthTokens {
    /// Tokens whose expiry is unknown.
    #[must_use]
    pub fn new(access_token: SecretString, refresh_token: SecretString) -> Self {
        Self {
            access_token,
            refresh_token,
            expires_at: None,
        }
    }

    /// Sets when the access token expires.
    #[must_use]
    pub fn with_expiry(mut self, expires_at: SystemTime) -> Self {
        self.expires_at = Some(expires_at);
        self
    }
}

/// An OAuth2 access token the client renews itself, with the refresh
/// token, through its own transport.
///
/// The access token is renewed a minute before it expires (at half of a
/// shorter lifetime, and never sooner than 10 s after the previous
/// renewal), and after a `401` (the request is then retried once). One renewal at a time: the
/// other requests wait for its result. Clones share the tokens, so one
/// `RefreshingToken` can serve a blocking and an async client.
///
/// **The refresh token changes at each renewal** on metabrainz.org, and
/// presenting an old one there revokes every token of the user for the
/// application. Hence:
/// - `on_refresh` must store the new tokens (it is called before any
///   request uses them); start the next run of the application from them;
/// - never use the same refresh token in two processes, or in two
///   `RefreshingToken`s;
/// - avoid cancelling a request while it renews the token (an async
///   request dropped mid-renewal may lose a token the server already
///   rotated). The request's own deadline never cuts a renewal short: it
///   gets the full [`Timeouts::total`](crate::config::Timeouts::total).
///
/// A renewal that was sent but got no answer (timeout, connection lost)
/// fails with a [`TokenError`] that is not
/// [transient](TokenError::is_transient): the server may have rotated the
/// refresh token anyway. The next request tries again; if the server then
/// refuses the refresh token, the user must sign in again.
///
/// When the server refuses the refresh token (revoked, expired, wrong
/// client), every authenticated request fails with
/// [`Error::Token`](crate::Error::Token) without being sent: the user must
/// sign in again, and a new `RefreshingToken` be built.
///
/// The token endpoint is derived from the server and the token: tokens of
/// applications registered on MetaBrainz start with `meba_` and are renewed
/// on `metabrainz.org` (`test.metabrainz.org` for `test.musicbrainz.org`),
/// older ones on the MusicBrainz server itself. For any other server (a
/// mirror), give it with [`token_url`](Self::token_url): the renewal sends
/// the client secret, which never goes to a server the application did not
/// name.
///
/// The client secret is sent with each renewal: this suits applications
/// that run on a server. An installed application should renew through
/// its own backend, with a [`TokenSource`] of its own.
///
/// ```no_run
/// # fn main() -> Result<(), Box<dyn std::error::Error>> {
/// use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
/// use musicbrainz_api::prelude::*;
///
/// # fn load() -> OAuthTokens { unimplemented!() }
/// # fn save(_: &OAuthTokens) {}
/// let token = RefreshingToken::new(
///     "my-client-id",
///     SecretString::new(std::env::var("CLIENT_SECRET")?),
///     load(),
///     |tokens: &OAuthTokens| save(tokens),
/// );
/// let client = musicbrainz_api_ureq::builder()
///     .user_agent(UserAgent::new("MyTagger", "1.2.0", Contact::email("me@example.com"))?)
///     .refreshing_token(token)
///     .build()?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RefreshingToken {
    inner: Arc<Inner>,
    token_url: Option<String>,
}

/// Called with the new tokens after each renewal.
type OnRefresh = dyn Fn(&OAuthTokens) + Send + Sync;

struct Inner {
    client_id: String,
    client_secret: SecretString,
    on_refresh: Box<OnRefresh>,
    state: Mutex<State>,
}

struct State {
    tokens: OAuthTokens,
    renew_at: RenewAt,
    /// The server rejected the current access token.
    stale: bool,
    /// A request is renewing the token.
    renewing: bool,
    /// The server refused the refresh token: why.
    refused: Option<String>,
}

/// When to renew the access token.
#[derive(Debug, Clone, Copy)]
enum RenewAt {
    /// No known expiry, or one beyond the clock's range: only a `401` makes
    /// the token due.
    Unknown,
    /// From the stored tokens, not compared with the monotonic clock yet.
    Wall(SystemTime),
    Mono(Instant),
}

impl RenewAt {
    /// `delay` after `now`. A sum beyond the clock's range never comes: it
    /// must not read as "due now", or each request would renew the token in
    /// a loop until its deadline.
    fn after(now: Instant, delay: Duration) -> Self {
        now.checked_add(delay).map_or(Self::Unknown, Self::Mono)
    }
}

impl RefreshingToken {
    /// Tokens of one user, for the application `client_id`.
    ///
    /// `on_refresh` receives the new tokens after each renewal; it must
    /// store them (see the type's documentation). It is called from the
    /// request that renewed the token, possibly inside an async runtime:
    /// keep it short.
    pub fn new(
        client_id: impl Into<String>,
        client_secret: SecretString,
        tokens: OAuthTokens,
        on_refresh: impl Fn(&OAuthTokens) + Send + Sync + 'static,
    ) -> Self {
        let renew_at = tokens.expires_at.map_or(RenewAt::Unknown, |at| {
            RenewAt::Wall(at.checked_sub(RENEW_BEFORE).unwrap_or(at))
        });
        Self {
            inner: Arc::new(Inner {
                client_id: client_id.into(),
                client_secret,
                on_refresh: Box::new(on_refresh),
                state: Mutex::new(State {
                    tokens,
                    renew_at,
                    stale: false,
                    renewing: false,
                    refused: None,
                }),
            }),
            token_url: None,
        }
    }

    /// The token endpoint, e.g. `https://metabrainz.org/oauth2/token`.
    /// Needed only for a server other than musicbrainz.org and its test
    /// and beta servers, with a token starting with `meba_`.
    ///
    /// # Errors
    ///
    /// [`ConfigError::InvalidSetting`] if `url` is not an `https://` URL.
    pub fn token_url(mut self, url: &str) -> Result<Self, ConfigError> {
        let valid = url
            .strip_prefix("https://")
            .is_some_and(|rest| !rest.is_empty() && !rest.contains(char::is_whitespace));
        if !valid {
            return Err(ConfigError::InvalidSetting {
                reason: format!("the token endpoint must be an https:// URL: `{url}`"),
            });
        }
        self.token_url = Some(url.to_owned());
        Ok(self)
    }

    /// The current tokens.
    #[must_use]
    pub fn tokens(&self) -> OAuthTokens {
        self.inner.lock().tokens.clone()
    }

    /// The token endpoint for `base`.
    pub(crate) fn endpoint(&self, base: &BaseUrl) -> Result<String, ConfigError> {
        let state = self.inner.lock();
        self.endpoint_for(base, &state.tokens)
    }

    fn endpoint_for(&self, base: &BaseUrl, tokens: &OAuthTokens) -> Result<String, ConfigError> {
        if let Some(url) = &self.token_url {
            return Ok(url.clone());
        }
        let metabrainz = tokens.refresh_token.expose().starts_with("meba_")
            || tokens.access_token.expose().starts_with("meba_");
        let url = match (base.host(), metabrainz) {
            ("musicbrainz.org" | "beta.musicbrainz.org", true) => {
                "https://metabrainz.org/oauth2/token".to_owned()
            }
            ("musicbrainz.org" | "beta.musicbrainz.org", false) => {
                "https://musicbrainz.org/oauth2/token".to_owned()
            }
            ("test.musicbrainz.org", true) => "https://test.metabrainz.org/oauth2/token".to_owned(),
            // Only a MusicBrainz server of the MetaBrainz Foundation is
            // trusted with the client secret without being named: a mirror
            // gets it only through an explicit `token_url`.
            (_, false) if base.is_musicbrainz_org() => format!("{}/oauth2/token", base.root()),
            (host, _) => {
                return Err(ConfigError::TokenUrlRequired {
                    host: host.to_owned(),
                });
            }
        };
        Ok(url)
    }

    /// The [`TokenSource`] side: the current access token.
    pub(crate) fn as_source(&self) -> Arc<dyn TokenSource> {
        Arc::new(Current(Arc::clone(&self.inner)))
    }

    /// Whether the token can be used now, or must be renewed first.
    pub(crate) fn acquire(&self, settings: &Settings, clock: Clock) -> Acquire {
        let mut state = self.inner.lock();
        if let Some(why) = &state.refused {
            return Acquire::Failed(refused_error(why));
        }
        if let RenewAt::Wall(at) = state.renew_at {
            let left = at.duration_since(clock.wall).unwrap_or(Duration::ZERO);
            state.renew_at = RenewAt::after(clock.mono, left);
        }
        let due = state.stale || matches!(state.renew_at, RenewAt::Mono(at) if clock.mono >= at);
        if !due {
            return Acquire::Ready;
        }
        if state.renewing {
            return Acquire::Wait(RENEWAL_POLL);
        }
        let request = match self.renewal_request(settings, &state.tokens) {
            Ok(r) => r,
            Err(e) => return Acquire::Failed(TokenError::new(e)),
        };
        state.renewing = true;
        Acquire::Renew(
            request,
            Lease {
                inner: Arc::clone(&self.inner),
            },
        )
    }

    fn renewal_request(
        &self,
        settings: &Settings,
        tokens: &OAuthTokens,
    ) -> Result<HttpRequest, ConfigError> {
        let url = self.endpoint_for(&settings.base_url, tokens)?;
        let mut headers = vec![("accept", "application/json".to_owned())];
        if let Some(ua) = &settings.user_agent {
            headers.push(("user-agent", ua.as_str().to_owned()));
        }
        headers.push((
            "content-type",
            "application/x-www-form-urlencoded".to_owned(),
        ));
        // `client_secret_post`: accepted by both servers, and free of the
        // encoding ambiguities of HTTP Basic credentials.
        let form = [
            ("grant_type", "refresh_token"),
            ("refresh_token", tokens.refresh_token.expose()),
            ("client_id", &self.inner.client_id),
            ("client_secret", self.inner.client_secret.expose()),
        ];
        let body = form
            .iter()
            .map(|(k, v)| format!("{k}={}", form_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        Ok(HttpRequest {
            method: Method::Post,
            url,
            headers,
            body: Some(Body {
                content_type: "application/x-www-form-urlencoded",
                bytes: body.into_bytes(),
            }),
        })
    }
}

impl fmt::Debug for RefreshingToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RefreshingToken")
            .field("client_id", &self.inner.client_id)
            .field("token_url", &self.token_url)
            .finish_non_exhaustive()
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, State> {
        // The state stays consistent: no code panics while holding it.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The token endpoint could not be reached.
#[derive(Debug, thiserror::Error)]
#[error("token renewal failed: {0}")]
pub(crate) struct RenewalFailed(#[source] pub(crate) crate::transport::TransportError);

/// The token endpoint answered 2xx with a body that is not a token response.
#[derive(Debug, thiserror::Error)]
#[error("unreadable token response")]
struct UnreadableTokenResponse(#[source] serde_json::Error);

/// The renewal request may have reached the server, but no answer came
/// back: the server may have renewed the token (and rotated the refresh
/// token) anyway.
#[derive(Debug, thiserror::Error)]
#[error(
    "token renewal failed: {0}; the server may have renewed the token anyway: \
     if the next renewal is refused, the user must sign in again"
)]
pub(crate) struct RenewalUnconfirmed(#[source] crate::transport::TransportError);

impl RenewalFailed {
    /// As a [`TokenError`]. Only a failed connection is transient: the
    /// request never reached the server. After a timeout or an I/O error,
    /// the server may have rotated the refresh token, and presenting the
    /// old one again revokes the user's tokens on metabrainz.org: the
    /// outcome is unknown, so the error is not marked retryable, and says
    /// so.
    pub(crate) fn into_token_error(self) -> TokenError {
        use crate::transport::TransportErrorKind as Kind;
        match self.0.kind() {
            Kind::Connect => TokenError::new(self).transient(),
            Kind::Timeout | Kind::Io | Kind::BodyTooLarge { .. } => {
                TokenError::new(RenewalUnconfirmed(self.0))
            }
            _ => TokenError::new(self),
        }
    }
}

fn refused_error(why: &str) -> TokenError {
    TokenError::msg(format!(
        "the refresh token was refused ({why}): the user must sign in again"
    ))
}

/// `application/x-www-form-urlencoded` value.
fn form_encode(value: &str) -> String {
    use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
    const FORM: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'*')
        .remove(b'-')
        .remove(b'.')
        .remove(b'_');
    utf8_percent_encode(value, FORM).to_string()
}

/// What the pipeline must do before an authenticated attempt.
#[derive(Debug)]
pub(crate) enum Acquire {
    /// The current token can be used.
    Ready,
    /// Another request is renewing the token: check again after this.
    Wait(Duration),
    /// Send this renewal request, then report its result to the lease.
    Renew(HttpRequest, Lease),
    /// No token can be had.
    Failed(TokenError),
}

/// The right to renew the token, held by one request at a time. Dropping
/// it (request finished or cancelled) lets another request renew.
pub(crate) struct Lease {
    inner: Arc<Inner>,
}

impl fmt::Debug for Lease {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Lease")
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.inner.lock().renewing = false;
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    token_type: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Deserialize)]
struct TokenErrorResponse {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

impl Lease {
    /// The token endpoint answered. On success, the new tokens are in
    /// place and handed to the application's callback.
    pub(crate) fn complete(&self, resp: &RawResponse, clock: Clock) -> Result<(), TokenError> {
        if !(200..300).contains(&resp.status) {
            return Err(self.failed(resp));
        }
        let parsed: TokenResponse = serde_json::from_slice(&resp.body)
            .map_err(|e| TokenError::new(UnreadableTokenResponse(e)))?;
        if let Some(kind) = &parsed.token_type {
            if !kind.eq_ignore_ascii_case("bearer") {
                return Err(TokenError::msg(format!(
                    "unsupported token type `{}` in the token response",
                    server_text(kind)
                )));
            }
        }
        if parsed.access_token.is_empty() {
            return Err(TokenError::msg("empty access token in the token response"));
        }
        let tokens = {
            let mut state = self.inner.lock();
            let lifetime = parsed.expires_in.map(Duration::from_secs);
            state.tokens = OAuthTokens {
                access_token: SecretString::new(parsed.access_token),
                // MusicBrainz may keep the same refresh token and omit it.
                refresh_token: parsed
                    .refresh_token
                    .filter(|t| !t.is_empty())
                    .map_or_else(|| state.tokens.refresh_token.clone(), SecretString::new),
                expires_at: lifetime.and_then(|l| clock.wall.checked_add(l)),
            };
            state.renew_at = lifetime.map_or(RenewAt::Unknown, |l| {
                let early = l
                    .saturating_sub(RENEW_BEFORE.min(l.div_f64(2.0)))
                    .max(MIN_RENEW_AFTER);
                RenewAt::after(clock.mono, early)
            });
            state.stale = false;
            state.tokens.clone()
        };
        (self.inner.on_refresh)(&tokens);
        Ok(())
    }

    /// A refusal of the refresh token is final; `429` and `5xx` answers
    /// are transient.
    fn failed(&self, resp: &RawResponse) -> TokenError {
        let body: Option<TokenErrorResponse> = serde_json::from_slice(&resp.body).ok();
        let code = body.as_ref().map(|b| b.error.as_str());
        let final_refusal = matches!(resp.status, 400 | 401)
            && matches!(
                code,
                Some("invalid_grant" | "invalid_client" | "unauthorized_client")
            );
        // The server's words go into error messages and logs: neutralised.
        let why = match &body {
            Some(TokenErrorResponse {
                error,
                error_description: Some(d),
            }) => format!("{}: {}", server_text(error), server_text(d)),
            Some(b) => server_text(&b.error),
            None => format!("HTTP {}", resp.status),
        };
        if final_refusal {
            let err = refused_error(&why);
            self.inner.lock().refused = Some(why);
            err
        } else {
            let e = TokenError::msg(format!("token renewal failed ({why})"));
            if resp.status == 429 || resp.status >= 500 {
                e.transient()
            } else {
                e
            }
        }
    }
}

/// The access token as a [`TokenSource`].
struct Current(Arc<Inner>);

impl TokenSource for Current {
    fn token(&self) -> Result<SecretString, TokenError> {
        let state = self.0.lock();
        match &state.refused {
            Some(why) => Err(refused_error(why)),
            None => Ok(state.tokens.access_token.clone()),
        }
    }

    fn rejected(&self, token: &SecretString) -> bool {
        let mut state = self.0.lock();
        if state.refused.is_some() {
            return false;
        }
        // Already replaced by another request otherwise.
        if state.tokens.access_token == *token {
            state.stale = true;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::panic,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::config::{Contact, UserAgent};

    fn tokens(prefix: &str) -> OAuthTokens {
        OAuthTokens::new(
            SecretString::new(format!("{prefix}access")),
            SecretString::new(format!("{prefix}refresh")),
        )
    }

    fn base(url: &str) -> BaseUrl {
        BaseUrl::parse(url).unwrap()
    }

    #[test]
    fn the_endpoint_follows_the_server_and_the_token() {
        let meba = RefreshingToken::new("id", SecretString::new("s"), tokens("meba_"), |_| {});
        let legacy = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {});
        let cases = [
            (
                &meba,
                "https://musicbrainz.org",
                "https://metabrainz.org/oauth2/token",
            ),
            (
                &meba,
                "https://beta.musicbrainz.org",
                "https://metabrainz.org/oauth2/token",
            ),
            (
                &meba,
                "https://test.musicbrainz.org",
                "https://test.metabrainz.org/oauth2/token",
            ),
            (
                &legacy,
                "https://musicbrainz.org",
                "https://musicbrainz.org/oauth2/token",
            ),
            (
                &legacy,
                "https://test.musicbrainz.org",
                "https://test.musicbrainz.org/oauth2/token",
            ),
            (
                &legacy,
                "https://beta.musicbrainz.org",
                "https://musicbrainz.org/oauth2/token",
            ),
        ];
        for (token, server, expected) in cases {
            assert_eq!(token.endpoint(&base(server)).unwrap(), expected, "{server}");
        }
        // One `meba_` token of the pair is enough to choose MetaBrainz.
        for (access, refresh) in [("meba_access", "refresh"), ("access", "meba_refresh")] {
            let pair = OAuthTokens::new(SecretString::new(access), SecretString::new(refresh));
            let mixed = RefreshingToken::new("id", SecretString::new("s"), pair, |_| {});
            assert_eq!(
                mixed.endpoint(&base("https://musicbrainz.org")).unwrap(),
                "https://metabrainz.org/oauth2/token",
                "{access} / {refresh}"
            );
        }
        // Another server never receives the client secret unless named.
        for token in [&meba, &legacy] {
            assert_eq!(
                token.endpoint(&base("https://mirror.example:8443/mb")),
                Err(ConfigError::TokenUrlRequired {
                    host: "mirror.example".to_owned()
                })
            );
        }
        let explicit = meba.token_url("https://auth.example/token").unwrap();
        assert_eq!(
            explicit.endpoint(&base("https://mirror.example")).unwrap(),
            "https://auth.example/token"
        );
        for bad in [
            "http://auth.example/token",
            "https://",
            "https://auth.example/to ken",
        ] {
            assert!(
                RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {})
                    .token_url(bad)
                    .is_err(),
                "{bad} was accepted"
            );
        }
    }

    fn settings() -> Settings {
        Settings {
            user_agent: Some(UserAgent::new("Test", "1", Contact::email("t@e.org")).unwrap()),
            ..Settings::default()
        }
    }

    fn clock(mono: Instant) -> Clock {
        Clock {
            mono,
            wall: SystemTime::UNIX_EPOCH,
        }
    }

    fn ok(body: &str) -> RawResponse {
        RawResponse::new(200, crate::transport::Headers::new(), body.into())
    }

    #[test]
    fn renewal_request_and_single_flight() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        let start = Instant::now();
        let token = RefreshingToken::new(
            "my app",
            SecretString::new("s&cret"),
            // Expired at the epoch, the wall clock of these tests.
            tokens("meba_").with_expiry(SystemTime::UNIX_EPOCH),
            move |t: &OAuthTokens| log.lock().unwrap().push(t.clone()),
        );
        let Acquire::Renew(req, lease) = token.acquire(&settings(), clock(start)) else {
            panic!("expected a renewal");
        };
        assert_eq!(req.method, Method::Post);
        assert_eq!(req.url, "https://metabrainz.org/oauth2/token");
        assert!(
            req.header("user-agent")
                .unwrap()
                .starts_with("Test/1 ( t@e.org )")
        );
        assert_eq!(
            String::from_utf8(req.body.unwrap().bytes).unwrap(),
            "grant_type=refresh_token&refresh_token=meba_refresh\
             &client_id=my%20app&client_secret=s%26cret"
        );
        // Meanwhile, the others wait.
        assert!(matches!(
            token.acquire(&settings(), clock(start)),
            Acquire::Wait(RENEWAL_POLL)
        ));
        lease
            .complete(
                &ok(
                    r#"{"access_token":"meba_a2","token_type":"Bearer","expires_in":3600,
                        "refresh_token":"meba_r2","scope":"musicbrainz:tag"}"#,
                ),
                clock(start),
            )
            .unwrap();
        drop(lease);
        let saved = seen.lock().unwrap().clone();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].access_token.expose(), "meba_a2");
        assert_eq!(saved[0].refresh_token.expose(), "meba_r2");
        assert_eq!(
            saved[0].expires_at,
            Some(SystemTime::UNIX_EPOCH + Duration::from_secs(3600))
        );
        assert_eq!(token.tokens(), saved[0]);
        // Fresh for 59 minutes.
        let later = start + Duration::from_secs(59 * 60 - 1);
        assert!(matches!(
            token.acquire(&settings(), clock(later)),
            Acquire::Ready
        ));
        let due = start + Duration::from_secs(59 * 60);
        assert!(matches!(
            token.acquire(&settings(), clock(due)),
            Acquire::Renew(..)
        ));
    }

    #[test]
    fn a_dropped_lease_lets_another_request_renew() {
        let token = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {});
        let source = token.as_source();
        let now = Instant::now();
        assert!(matches!(
            token.acquire(&settings(), clock(now)),
            Acquire::Ready
        ));
        // A 401 makes the token stale.
        assert!(source.rejected(&SecretString::new("access")));
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        drop(lease);
        assert!(matches!(
            token.acquire(&settings(), clock(now)),
            Acquire::Renew(..)
        ));
    }

    #[test]
    fn debug_output_shows_no_secret() {
        let token = RefreshingToken::new(
            "client-x",
            SecretString::new("client-secret"),
            tokens("t_"),
            |_| {},
        );
        let shown = format!("{token:?}");
        assert!(shown.starts_with("RefreshingToken"), "{shown}");
        assert!(shown.contains("client-x"), "{shown}");
        for secret in ["client-secret", "t_access", "t_refresh"] {
            assert!(!shown.contains(secret), "{shown}");
        }
        assert!(token.as_source().rejected(&SecretString::new("t_access")));
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(Instant::now())) else {
            panic!("expected a renewal");
        };
        assert_eq!(format!("{lease:?}"), "Lease");
    }

    #[test]
    fn an_unreadable_token_response_keeps_its_cause() {
        let token = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {
            panic!("no new tokens")
        });
        assert!(token.as_source().rejected(&SecretString::new("access")));
        let now = Instant::now();
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        let garbled = RawResponse::new(200, crate::transport::Headers::new(), b"<html>".to_vec());
        let err = lease.complete(&garbled, clock(now)).unwrap_err();
        assert_eq!(err.to_string(), "unreadable token response");
        let inner = err.into_inner();
        let cause = std::error::Error::source(&*inner).map(ToString::to_string);
        assert!(cause.is_some_and(|c| c.contains("expected value")));
    }

    #[test]
    fn a_refused_refresh_token_is_final() {
        let token = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {
            panic!("no new tokens")
        });
        let source = token.as_source();
        assert!(source.rejected(&SecretString::new("access")));
        let now = Instant::now();
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        // A server error may pass.
        let busy = RawResponse::new(503, crate::transport::Headers::new(), Vec::new());
        let err = lease.complete(&busy, clock(now)).unwrap_err();
        assert!(err.to_string().contains("HTTP 503"), "{err}");
        drop(lease);
        // Even with a refusal code: only a 400 or a 401 is final.
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        let failing = RawResponse::new(
            500,
            crate::transport::Headers::new(),
            br#"{"error":"invalid_grant"}"#.to_vec(),
        );
        let err = lease.complete(&failing, clock(now)).unwrap_err();
        assert!(err.to_string().contains("invalid_grant"), "{err}");
        drop(lease);
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        let refused = RawResponse::new(
            400,
            crate::transport::Headers::new(),
            br#"{"error":"invalid_grant","error_description":"Invalid\nrefresh token"}"#.to_vec(),
        );
        let err = lease.complete(&refused, clock(now)).unwrap_err();
        assert!(err.to_string().contains("invalid_grant"), "{err}");
        // The server's description cannot split a log line.
        assert!(
            err.to_string().contains("Invalid\u{FFFD}refresh token"),
            "{err}"
        );
        drop(lease);
        assert!(matches!(
            token.acquire(&settings(), clock(now)),
            Acquire::Failed(_)
        ));
        assert!(source.token().is_err());
        assert!(!source.rejected(&SecretString::new("access")));
    }

    #[test]
    fn a_missing_refresh_token_keeps_the_old_one() {
        let token = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {});
        assert!(token.as_source().rejected(&SecretString::new("access")));
        let now = Instant::now();
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        lease
            .complete(&ok(r#"{"access_token":"a2","expires_in":60}"#), clock(now))
            .unwrap();
        assert_eq!(token.tokens().refresh_token.expose(), "refresh");
        // A short lifetime: renewed at half of it.
        drop(lease);
        assert!(matches!(
            token.acquire(&settings(), clock(now + Duration::from_secs(29))),
            Acquire::Ready
        ));
        let Acquire::Renew(_, lease) =
            token.acquire(&settings(), clock(now + Duration::from_secs(30)))
        else {
            panic!("expected a renewal");
        };
        let err = lease
            .complete(
                &ok(r#"{"access_token":"a3","token_type":"mac"}"#),
                clock(now),
            )
            .unwrap_err();
        assert!(err.to_string().contains("mac"));
    }

    /// Found by fuzzing: a lifetime beyond the clock's range made the token
    /// due at once, so a request renewed it in a loop.
    #[test]
    fn an_expiry_beyond_the_clock_is_not_due_now() {
        let now = Instant::now() + Duration::from_secs(3600);
        let token = RefreshingToken::new("id", SecretString::new("s"), tokens(""), |_| {});
        let source = token.as_source();
        assert!(source.rejected(&SecretString::new("access")));
        let Acquire::Renew(_, lease) = token.acquire(&settings(), clock(now)) else {
            panic!("expected a renewal");
        };
        let body = format!(r#"{{"access_token":"a2","expires_in":{}}}"#, u64::MAX);
        lease.complete(&ok(&body), clock(now)).unwrap();
        drop(lease);
        assert!(matches!(
            token.acquire(&settings(), clock(now)),
            Acquire::Ready
        ));
        // A `401` still renews it.
        assert!(source.rejected(&SecretString::new("a2")));
        assert!(matches!(
            token.acquire(&settings(), clock(now)),
            Acquire::Renew(..)
        ));

        // Same for stored tokens, where the system clock reaches that far.
        let far = Duration::from_secs(i64::MAX.unsigned_abs());
        if let Some(expiry) = SystemTime::UNIX_EPOCH.checked_add(far) {
            let stored = tokens("").with_expiry(expiry);
            let token = RefreshingToken::new("id", SecretString::new("s"), stored, |_| {});
            assert!(matches!(
                token.acquire(&settings(), clock(now)),
                Acquire::Ready
            ));
        }
    }

    #[test]
    fn secrets_stay_out_of_debug_output() {
        let token = RefreshingToken::new("id", SecretString::new("hunter2"), tokens("x"), |_| {});
        let dbg = format!("{token:?} {:?}", token.tokens());
        assert!(!dbg.contains("hunter2") && !dbg.contains("xaccess") && !dbg.contains("xrefresh"));
    }
}
