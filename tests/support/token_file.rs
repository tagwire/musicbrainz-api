//! The token file of the live tests, written by `cargo xtask oauth-login`
//! and kept up to date here: refresh tokens rotate, so each renewal is
//! saved at once. Included with `#[path]` by the live tests.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use musicbrainz_api::auth::{OAuthTokens, RefreshingToken};
use musicbrainz_api::config::SecretString;

#[derive(serde::Deserialize, serde::Serialize)]
struct Stored {
    client_id: String,
    client_secret: String,
    access_token: String,
    refresh_token: String,
    /// Seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
}

/// The path in `MB_TEST_OAUTH_FILE`, if set.
pub(crate) fn path() -> Option<PathBuf> {
    std::env::var_os("MB_TEST_OAUTH_FILE").map(PathBuf::from)
}

/// A token read from `path`, saved back after each renewal; `on_saved` is
/// called then. With `expired`, the stored expiry is ignored and the first
/// request renews the token.
pub(crate) fn load(
    path: &Path,
    expired: bool,
    on_saved: impl Fn() + Send + Sync + 'static,
) -> RefreshingToken {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|e| panic!("{}: {e} (run `cargo xtask oauth-login`)", path.display()));
    let stored: Stored = serde_json::from_str(&text).expect("token file: invalid JSON");
    let mut tokens = OAuthTokens::new(
        SecretString::new(stored.access_token),
        SecretString::new(stored.refresh_token),
    );
    let expiry = if expired {
        Some(UNIX_EPOCH)
    } else {
        stored
            .expires_at
            .and_then(|s| UNIX_EPOCH.checked_add(Duration::from_secs(s)))
    };
    if let Some(at) = expiry {
        tokens = tokens.with_expiry(at);
    }
    let file = path.to_owned();
    let (client_id, client_secret) = (stored.client_id.clone(), stored.client_secret.clone());
    RefreshingToken::new(
        stored.client_id,
        SecretString::new(stored.client_secret),
        tokens,
        move |new: &OAuthTokens| {
            let rewritten = Stored {
                client_id: client_id.clone(),
                client_secret: client_secret.clone(),
                access_token: new.access_token.expose().to_owned(),
                refresh_token: new.refresh_token.expose().to_owned(),
                expires_at: new
                    .expires_at
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
            };
            std::fs::write(&file, serde_json::to_string_pretty(&rewritten).unwrap())
                .expect("the new tokens must be saved");
            on_saved();
        },
    )
}

/// Seconds left before `at`.
#[allow(dead_code, reason = "not used by every live test")]
pub(crate) fn seconds_left(at: SystemTime) -> u64 {
    at.duration_since(SystemTime::now())
        .unwrap_or_default()
        .as_secs()
}
