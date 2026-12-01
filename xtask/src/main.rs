//! Project tasks.
//!
//! `cargo xtask record [--only <substring>]` records the fixtures listed in
//! `tests/fixtures/manifest.toml` from musicbrainz.org, through the crate's
//! own rate limiter (1 request / 1.1 s). The contact sent in the User-Agent
//! comes from the `MB_CONTACT` environment variable (e-mail or URL).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use musicbrainz_api::BlockingClient;
use musicbrainz_api::config::{Contact, UserAgent};
use musicbrainz_api::endpoint::{Endpoint, PathWriter, QueryWriter};
use musicbrainz_api::transport::RawResponse;
use serde::Deserialize;

#[derive(Deserialize)]
struct Manifest {
    case: Vec<Case>,
}

#[derive(Deserialize)]
struct Case {
    file: String,
    path: Vec<String>,
    #[serde(default)]
    inc: Vec<String>,
    /// Extra query pairs (browse parameters…).
    #[serde(default)]
    query: Vec<(String, String)>,
    #[serde(default = "ok")]
    status: u16,
}

const fn ok() -> u16 {
    200
}

/// Raw GET: the recorder stores bodies verbatim, whatever the status.
struct RawGet<'a>(&'a Case);

impl Endpoint for RawGet<'_> {
    type Output = RawResponse;

    fn path(&self, out: &mut PathWriter) {
        for s in &self.0.path {
            out.segment(s);
        }
    }

    fn query(&self, out: &mut QueryWriter) {
        for (k, v) in &self.0.query {
            out.pair(k, v);
        }
        if !self.0.inc.is_empty() {
            out.pair_joined("inc", '+', self.0.inc.iter().map(String::as_str));
        }
    }

    fn parse(&self, resp: RawResponse) -> Result<RawResponse, musicbrainz_api::Error> {
        Ok(resp)
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

fn record(only: Option<&str>) -> Result<(), String> {
    let contact = std::env::var("MB_CONTACT")
        .map_err(|_| "set MB_CONTACT to an e-mail address or URL for the User-Agent".to_owned())?;
    let contact = if contact.contains('@') {
        Contact::email(contact)
    } else {
        Contact::url(contact)
    };
    let ua = UserAgent::new(
        "musicbrainz-api-fixtures",
        env!("CARGO_PKG_VERSION"),
        contact,
    )
    .map_err(|e| e.to_string())?;
    let client = BlockingClient::builder()
        .user_agent(ua)
        .build()
        .map_err(|e| e.to_string())?;

    let fixtures = root().join("tests/fixtures");
    let manifest: Manifest = toml::from_str(
        &std::fs::read_to_string(fixtures.join("manifest.toml")).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let mut failures = 0u32;
    for case in manifest
        .case
        .iter()
        .filter(|c| only.is_none_or(|o| c.file.contains(o)))
    {
        let resp = client
            .execute(&RawGet(case))
            .map_err(|e| format!("{}: {e}", case.file))?;
        if resp.status != case.status {
            eprintln!(
                "✗ {}: status {} (expected {})",
                case.file, resp.status, case.status
            );
            failures = failures.saturating_add(1);
            continue;
        }
        // Pretty-printed with sorted keys, for readable diffs.
        let value: serde_json::Value = serde_json::from_slice(&resp.body)
            .map_err(|e| format!("{}: not JSON: {e}", case.file))?;
        let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
        text.push('\n');
        let target = fixtures.join(&case.file);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&target, text).map_err(|e| e.to_string())?;
        eprintln!("✓ {}", case.file);
    }
    if let Some(stats) = client.throttle_stats() {
        eprintln!(
            "throttle: interval {:?}, rate-limited {}, waited {:?}",
            stats.interval, stats.rate_limited_total, stats.waited_total
        );
    }
    if failures > 0 {
        return Err(format!("{failures} case(s) with an unexpected status"));
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("record") => {
            let only = match (args.get(1).map(String::as_str), args.get(2)) {
                (Some("--only"), Some(o)) => Some(o.as_str()),
                _ => None,
            };
            record(only)
        }
        _ => Err("usage: cargo xtask record [--only <substring>]".to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
