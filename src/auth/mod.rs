//! OAuth2 authentication: where the bearer token comes from.
//!
//! A request that needs authentication (private data, submissions) asks
//! the client's [`TokenSource`] for a token just before it is sent. If the
//! server answers `401`, the source is told the token was rejected and,
//! if it has a new one, the request is retried **once**, through the rate
//! limiter like any other attempt.
//!
//! Getting the first token (authorization page, browser, local redirect)
//! depends on each application and stays outside this crate. MusicBrainz
//! accounts move to MetaBrainz: applications registered there get tokens
//! starting with `meba_` and scopes such as `musicbrainz:tag`.
//!
//! With the `oauth` feature, [`RefreshingToken`] renews the access token
//! itself, with the refresh token, before it expires or after a `401`.

use std::fmt;
use std::sync::Arc;

use crate::config::SecretString;

#[cfg(feature = "oauth")]
pub(crate) mod oauth;
#[cfg(feature = "oauth")]
pub use oauth::{OAuthTokens, RefreshingToken};

/// Where the bearer token of authenticated requests comes from.
///
/// [`ClientBuilder::oauth_token`](crate::ClientBuilder::oauth_token)
/// installs a fixed token; implement this trait to supply tokens your
/// application refreshes itself (for instance through its own backend,
/// which holds the client secret).
///
/// `token` is called before each authenticated request, and `rejected`
/// after a `401`, from any thread and, with the async client, from inside
/// the runtime: both must return quickly, from a cached value, and never
/// block on I/O. Do slow work (network) elsewhere, for instance in a task
/// that refreshes the cached token; [`RefreshingToken`] (`oauth`) renews
/// through the client's own transport instead, without blocking.
///
/// ```
/// use std::sync::Mutex;
/// use musicbrainz_api::config::SecretString;
/// use musicbrainz_api::auth::{TokenError, TokenSource};
///
/// /// A token another part of the application keeps up to date.
/// struct Shared(Mutex<Option<SecretString>>);
///
/// impl TokenSource for Shared {
///     fn token(&self) -> Result<SecretString, TokenError> {
///         let guard = self.0.lock().map_err(|_| TokenError::msg("poisoned"))?;
///         guard.clone().ok_or_else(|| TokenError::msg("not signed in"))
///     }
/// }
/// ```
pub trait TokenSource: Send + Sync + 'static {
    /// The token to send now.
    ///
    /// # Errors
    ///
    /// [`TokenError`] when no token is available; the request fails with
    /// [`Error::Token`](crate::Error::Token) without being sent.
    fn token(&self) -> Result<SecretString, TokenError>;

    /// The server refused `token` with a `401`. Returns `true` when a
    /// different token is now available, in which case the request is
    /// retried once; `false` (the default) gives up with
    /// an [`Error::Status`](crate::Error::Status) `401`.
    fn rejected(&self, token: &SecretString) -> bool {
        let _ = token;
        false
    }
}

/// A fixed token, installed by `oauth_token`.
pub(crate) struct StaticToken(pub(crate) SecretString);

impl TokenSource for StaticToken {
    fn token(&self) -> Result<SecretString, TokenError> {
        Ok(self.0.clone())
    }
}

/// The client's token source, shared by every clone of the client.
#[derive(Clone)]
pub(crate) struct Auth {
    pub(crate) source: Arc<dyn TokenSource>,
    /// Renews the token through the client's transport (`oauth`).
    #[cfg(feature = "oauth")]
    pub(crate) renewal: Option<RefreshingToken>,
}

impl Auth {
    pub(crate) fn fixed(token: SecretString) -> Self {
        Self::from_source(Arc::new(StaticToken(token)))
    }

    pub(crate) fn from_source(source: Arc<dyn TokenSource>) -> Self {
        Self {
            source,
            #[cfg(feature = "oauth")]
            renewal: None,
        }
    }

    #[cfg(feature = "oauth")]
    pub(crate) fn refreshing(token: RefreshingToken) -> Self {
        Self {
            source: token.as_source(),
            renewal: Some(token),
        }
    }

    /// Checks what can be checked once the server is known: the token
    /// endpoint of a refreshing token.
    #[cfg(feature = "oauth")]
    pub(crate) fn check(
        &self,
        base: &crate::config::BaseUrl,
    ) -> Result<(), crate::config::ConfigError> {
        if let Some(renewal) = &self.renewal {
            renewal.endpoint(base)?;
        }
        Ok(())
    }
}

impl fmt::Debug for Auth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\"<redacted>\"")
    }
}

/// A [`TokenSource`] could not supply a token.
///
/// It displays as the underlying error, and its
/// [`source`](std::error::Error::source) is that error's source.
#[derive(Debug)]
pub struct TokenError {
    inner: Box<dyn std::error::Error + Send + Sync>,
    transient: bool,
}

impl TokenError {
    /// Wraps the underlying error.
    pub fn new(source: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self {
            inner: source.into(),
            transient: false,
        }
    }

    /// An error with only a message.
    pub fn msg(message: impl fmt::Display) -> Self {
        Self::new(message.to_string())
    }

    /// Marks the failure as one that may pass on a new attempt (network
    /// failure, authorization server unavailable), as opposed to a refusal
    /// that needs the user to sign in again.
    /// [`Error::is_retryable`](crate::Error::is_retryable) is then `true`.
    #[must_use]
    pub const fn transient(mut self) -> Self {
        self.transient = true;
        self
    }

    /// Whether a new attempt may succeed: see [`transient`](Self::transient).
    #[must_use]
    pub const fn is_transient(&self) -> bool {
        self.transient
    }

    /// The underlying error.
    #[must_use]
    pub fn into_inner(self) -> Box<dyn std::error::Error + Send + Sync> {
        self.inner
    }
}

impl fmt::Display for TokenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(f)
    }
}

impl std::error::Error for TokenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.inner.source()
    }
}
