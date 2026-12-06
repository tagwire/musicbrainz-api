//! `cargo xtask oauth-login [--provider metabrainz|musicbrainz] [--out <file>]`:
//! signs the test account in once (authorization code grant) and writes its
//! tokens to a git-ignored JSON file, for `tests/oauth_live.rs`.
//!
//! The provider is where the application is registered:
//! `test.metabrainz.org` (default; tokens start with `meba_`) or, for an
//! application registered on `test.musicbrainz.org` itself, `musicbrainz`
//! (type "Web application", so that the redirect URI may be
//! `http://localhost:<port>/…`).
//!
//! The application's credentials come from the environment, never from
//! the command line (shell history):
//! - `MB_OAUTH_CLIENT_ID`, `MB_OAUTH_CLIENT_SECRET`: the application
//!   registered on `test.metabrainz.org`;
//! - `MB_OAUTH_REDIRECT_URI`: one of its registered redirect URIs. With
//!   `http://localhost:<port>/…` or `http://127.0.0.1:<port>/…`, the
//!   redirect is caught by a local listener; otherwise paste the address
//!   the browser lands on.
//!
//! No token is ever printed.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;

use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use serde::{Deserialize, Serialize};

use crate::project;

/// Where the application is registered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Provider {
    MetaBrainz,
    MusicBrainz,
}

impl Provider {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "metabrainz" => Some(Self::MetaBrainz),
            "musicbrainz" => Some(Self::MusicBrainz),
            _ => None,
        }
    }

    const fn root(self) -> &'static str {
        match self {
            Self::MetaBrainz => "https://test.metabrainz.org",
            Self::MusicBrainz => "https://test.musicbrainz.org",
        }
    }

    /// What the live tests need.
    const fn scopes(self) -> &'static str {
        match self {
            Self::MetaBrainz => "musicbrainz:tag musicbrainz:rating musicbrainz:collection",
            Self::MusicBrainz => "tag rating collection",
        }
    }
}

/// The file read by `tests/oauth_live.rs`.
#[derive(Serialize)]
struct Stored<'a> {
    client_id: &'a str,
    client_secret: &'a str,
    access_token: &'a str,
    refresh_token: &'a str,
    /// Seconds since the Unix epoch.
    #[serde(skip_serializing_if = "Option::is_none")]
    expires_at: Option<u64>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    scope: Option<String>,
}

#[derive(Deserialize)]
struct TokenError {
    error: String,
    #[serde(default)]
    error_description: Option<String>,
}

pub(crate) fn run(provider: Provider, out: &Path) -> Result<(), String> {
    let git_ignored = out
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.starts_with(".env."));
    if !git_ignored {
        return Err(format!(
            "{}: the file name must start with `.env.` so that git ignores it",
            out.display()
        ));
    }
    let client_id = env("MB_OAUTH_CLIENT_ID")?;
    let client_secret = env("MB_OAUTH_CLIENT_SECRET")?;
    let redirect_uri = env("MB_OAUTH_REDIRECT_URI")?;
    let state = random_state();
    let mut url = format!(
        "{}/oauth2/authorize?response_type=code&client_id={}&redirect_uri={}&scope={}\
         &state={state}&approval_prompt=force",
        provider.root(),
        enc(&client_id),
        enc(&redirect_uri),
        enc(provider.scopes()),
    );
    if provider == Provider::MusicBrainz {
        // Without it, MusicBrainz issues no refresh token.
        url.push_str("&access_type=offline");
    }
    eprintln!("Open this page, sign in with the TEST account and allow access:\n\n  {url}\n");
    open_browser(&url);

    let redirected = match local_address(&redirect_uri) {
        Some(addr) => wait_for_redirect(&addr)?,
        None => prompt("Paste the full address the browser was sent to, then press Enter:")?,
    };
    let params = query_params(&redirected);
    if let Some(e) = params.get("error") {
        return Err(format!("authorization refused: {e}"));
    }
    if params.get("state") != Some(&state) {
        return Err("the `state` returned does not match: start again".to_owned());
    }
    let code = params
        .get("code")
        .ok_or("no `code` in the redirect address")?;

    let tokens = exchange(provider, code, &client_id, &client_secret, &redirect_uri)?;
    let refresh_token = tokens
        .refresh_token
        .as_deref()
        .ok_or("the server returned no refresh token: check the application's settings")?;
    let json = serde_json::to_string_pretty(&Stored {
        client_id: &client_id,
        client_secret: &client_secret,
        access_token: &tokens.access_token,
        refresh_token,
        expires_at: tokens.expires_in.and_then(|s| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
            now.ok().map(|d| d.as_secs().saturating_add(s))
        }),
    })
    .map_err(|e| e.to_string())?;
    write_private(out, json.as_bytes())?;
    eprintln!(
        "Tokens written to {} (scopes: {}; access token valid for {} s).\n\
         Run: MB_TEST_OAUTH_FILE={} cargo test --all-features --test oauth_live -- --ignored --nocapture",
        out.display(),
        tokens.scope.as_deref().unwrap_or("?"),
        tokens.expires_in.unwrap_or(0),
        out.display(),
    );
    Ok(())
}

fn env(name: &str) -> Result<String, String> {
    std::env::var(name)
        .ok()
        .filter(|v| !v.trim().is_empty())
        .map(|v| v.trim().to_owned())
        .ok_or_else(|| format!("{name} is not set"))
}

fn enc(s: &str) -> String {
    utf8_percent_encode(s, NON_ALPHANUMERIC).to_string()
}

/// Unpredictable enough for a one-off CSRF check. `RandomState` keys
/// SipHash with 128 bits drawn from the operating system's random source:
/// without those keys, the two hashes cannot be guessed, even knowing the
/// time and the process id they are computed from. Not a general-purpose
/// CSPRNG, which a single local login of the test account does not need
/// (and which would add a dependency).
fn random_state() -> String {
    use std::hash::{BuildHasher, RandomState};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let a = RandomState::new().hash_one(nanos);
    let b = RandomState::new().hash_one(std::process::id());
    format!("{a:016x}{b:016x}")
}

fn open_browser(url: &str) {
    let opener = if cfg!(target_os = "macos") {
        "open"
    } else if cfg!(windows) {
        "explorer"
    } else {
        "xdg-open"
    };
    // Best effort: the address is printed anyway.
    let _ = std::process::Command::new(opener).arg(url).status();
}

/// `127.0.0.1:<port>` for a redirect URI on this machine with a port.
fn local_address(redirect_uri: &str) -> Option<String> {
    let rest = redirect_uri.strip_prefix("http://")?;
    let authority = rest.split('/').next()?;
    let (host, port) = authority.split_once(':')?;
    let port: u16 = port.parse().ok()?;
    matches!(host, "localhost" | "127.0.0.1").then(|| format!("127.0.0.1:{port}"))
}

/// Waits for the browser's redirect and returns its request target.
fn wait_for_redirect(addr: &str) -> Result<String, String> {
    let listener = TcpListener::bind(addr).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    eprintln!("Waiting for the redirect on http://{addr} …");
    for stream in listener.incoming() {
        let mut stream = stream.map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(&stream)
            .read_line(&mut line)
            .map_err(|e| e.to_string())?;
        // `GET /callback?code=…&state=… HTTP/1.1`
        let target = line.split_whitespace().nth(1).unwrap_or("").to_owned();
        let done = target.contains("code=") || target.contains("error=");
        let page = if done {
            "Done: you can close this tab and go back to the terminal."
        } else {
            "Waiting for the authorization redirect."
        };
        let _ = write!(
            stream,
            "HTTP/1.1 200 OK\r\ncontent-type: text/plain; charset=utf-8\r\n\
             content-length: {}\r\nconnection: close\r\n\r\n{page}",
            page.len()
        );
        if done {
            return Ok(target);
        }
    }
    Err("the listener stopped".to_owned())
}

fn prompt(question: &str) -> Result<String, String> {
    eprintln!("{question}");
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    Ok(line.trim().to_owned())
}

/// Parameters of the query string of a URL or request target.
fn query_params(url: &str) -> HashMap<String, String> {
    let query = url.split_once('?').map_or("", |(_, q)| q);
    let query = query.split('#').next().unwrap_or("");
    let decode = |s: &str| {
        percent_decode_str(&s.replace('+', " "))
            .decode_utf8_lossy()
            .into_owned()
    };
    query
        .split('&')
        .filter_map(|pair| pair.split_once('='))
        .map(|(k, v)| (decode(k), decode(v)))
        .collect()
}

fn exchange(
    provider: Provider,
    code: &str,
    client_id: &str,
    client_secret: &str,
    redirect_uri: &str,
) -> Result<TokenResponse, String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .build()
        .into();
    let mut resp = agent
        .post(format!("{}/oauth2/token", provider.root()))
        .header("user-agent", project::user_agent().as_str())
        .header("accept", "application/json")
        .send_form([
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("client_id", client_id),
            ("client_secret", client_secret),
        ])
        .map_err(|e| format!("token request failed: {e}"))?;
    let status = resp.status().as_u16();
    let body = resp
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("token response unreadable: {e}"))?;
    if !(200..300).contains(&status) {
        let why = serde_json::from_str::<TokenError>(&body).map_or_else(
            |_| format!("HTTP {status}"),
            |e| match e.error_description {
                Some(d) => format!("{}: {d}", e.error),
                None => e.error,
            },
        );
        return Err(format!("the code exchange was refused ({why})"));
    }
    serde_json::from_str(&body).map_err(|e| format!("token response unreadable: {e}"))
}

/// Writes the file readable by its owner only: the bytes go to a new
/// temporary file (`0600` on Unix), which then replaces `path`. An
/// existing file with wider permissions never receives the secrets.
fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let fail = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(format!(".{}.tmp", std::process::id()));
    let tmp = path.with_file_name(name);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options
        .open(&tmp)
        .and_then(|mut file| file.write_all(bytes).and_then(|()| file.sync_all()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(fail(path, e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An existing file readable by others is replaced, not written into.
    #[cfg(unix)]
    #[test]
    fn secrets_never_land_in_a_world_readable_file() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("xtask-private-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".env.oauth");
        std::fs::write(&path, b"old").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&path, b"secret").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"secret");
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn redirect_targets() {
        assert_eq!(
            local_address("http://localhost:8765/callback").as_deref(),
            Some("127.0.0.1:8765")
        );
        assert_eq!(local_address("http://localhost/callback"), None);
        assert_eq!(local_address("https://example.org:8443/cb"), None);
        let p = query_params("/callback?code=a%2Fb&state=x+y");
        assert_eq!(p.get("code").map(String::as_str), Some("a/b"));
        assert_eq!(p.get("state").map(String::as_str), Some("x y"));
    }
}
