//! Project tasks.
//!
//! `cargo xtask record [--only <substring>] [--missing]` records the
//! fixtures listed in
//! `tests/fixtures/manifest.toml` from musicbrainz.org, through the crate's
//! own rate limiter (1 request / 2 s), with the project's User-Agent
//! ([`project::user_agent`]).
//!
//! `cargo xtask oauth-login [--provider metabrainz|musicbrainz] [--out <file>]`
//! signs the test account in on test.metabrainz.org or test.musicbrainz.org
//! and writes its tokens for the live OAuth test
//! (see [`oauth_login`]).
//!
//! Cases marked `local = true` contain CC BY-NC-SA data (tags, ratings,
//! genres, annotations): they are written to `resources/fixtures/`, which is
//! git-ignored and never published.

mod oauth_login;
mod project;
mod schema;
mod stress;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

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
    /// CC BY-NC-SA content: recorded under `resources/`, kept out of git.
    #[serde(default)]
    local: bool,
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

/// Supplementary data under CC BY-NC-SA 3.0.
const SUPPLEMENTARY_KEYS: [&str; 9] = [
    "tags",
    "genres",
    "rating",
    "ratings",
    "annotation",
    "user-tags",
    "user-genres",
    "user-rating",
    "user-ratings",
];

/// Removes the supplementary keys at any depth; returns how many were removed.
fn strip_supplementary(value: &mut serde_json::Value) -> usize {
    match value {
        serde_json::Value::Object(map) => {
            let before = map.len();
            map.retain(|k, _| !SUPPLEMENTARY_KEYS.contains(&k.as_str()));
            let mut removed = before.saturating_sub(map.len());
            for v in map.values_mut() {
                removed = removed.saturating_add(strip_supplementary(v));
            }
            removed
        }
        serde_json::Value::Array(items) => items
            .iter_mut()
            .map(strip_supplementary)
            .fold(0, usize::saturating_add),
        _ => 0,
    }
}

/// [`strip_supplementary`], except that the `genres` list of `genre/all`
/// is the genre entities themselves (core data), not genres applied to an
/// entity: it is kept, and only its items are stripped.
fn strip_case(path: &[String], value: &mut serde_json::Value) -> usize {
    let all_genres = path == ["genre", "all"];
    let kept = if all_genres {
        value.as_object_mut().and_then(|m| m.remove("genres"))
    } else {
        None
    };
    let mut removed = strip_supplementary(value);
    if let Some(mut genres) = kept {
        removed = removed.saturating_add(strip_supplementary(&mut genres));
        if let Some(map) = value.as_object_mut() {
            map.insert("genres".to_owned(), genres);
        }
    }
    removed
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// Where a case is written: `resources/fixtures/` for local-only cases.
fn target_of(case: &Case, fixtures: &Path) -> PathBuf {
    if case.local {
        root().join("resources/fixtures").join(&case.file)
    } else {
        fixtures.join(&case.file)
    }
}

/// `only`: cases whose file contains it; `missing`: cases not recorded yet.
/// `committed_only`: skips the `local` cases (licensed or personal data),
/// for runs whose output may be published.
fn record(only: Option<&str>, missing: bool, committed_only: bool) -> Result<(), String> {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(project::user_agent())
        // Unattended tool: ride out 503 bursts rather than give up.
        .retry(musicbrainz_api::config::RetryPolicy::default().with_max_attempts(10))
        .deadline(std::time::Duration::from_secs(600))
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
        .filter(|c| !missing || !target_of(c, &fixtures).exists())
        .filter(|c| !committed_only || !c.local)
    {
        let resp = match client.execute(&RawGet(case)) {
            Ok(resp) => resp,
            Err(e) => {
                eprintln!("✗ {}: {e}", case.file);
                failures = failures.saturating_add(1);
                continue;
            }
        };
        if resp.status != case.status {
            eprintln!(
                "✗ {}: status {} (expected {})",
                case.file, resp.status, case.status
            );
            failures = failures.saturating_add(1);
            continue;
        }
        // Pretty-printed with sorted keys, for readable diffs.
        let mut value: serde_json::Value = serde_json::from_slice(&resp.body)
            .map_err(|e| format!("{}: not JSON: {e}", case.file))?;
        // Committed fixtures never carry CC BY-NC-SA data, even when the
        // API adds it by default (search results include tags).
        let removed = if case.local {
            0
        } else {
            strip_case(&case.path, &mut value)
        };
        if removed > 0 {
            eprintln!("  {}: removed {removed} CC BY-NC-SA field(s)", case.file);
        }
        let mut text = serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?;
        text.push('\n');
        let target = target_of(case, &fixtures);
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
        return Err(format!(
            "{failures} case(s) failed; re-run with --only to retry them"
        ));
    }
    Ok(())
}

const USAGE: &str = "usage: cargo xtask record [--only <substring>] [--missing] [--committed-only]\n       cargo xtask check-schema <musicbrainz_mmd-2.0.rng>\n       cargo xtask oauth-login [--provider metabrainz|musicbrainz] [--out <.env.file>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("stress") => stress::run(&args[1..]).map_err(|e| e.to_string()),
        Some("record") => {
            let mut only = None;
            let mut missing = false;
            let mut committed_only = false;
            let mut rest = args.iter().skip(1);
            let mut usage_error = false;
            while let Some(arg) = rest.next() {
                match arg.as_str() {
                    "--only" => only = rest.next().map(String::as_str),
                    "--missing" => missing = true,
                    "--committed-only" => committed_only = true,
                    _ => usage_error = true,
                }
            }
            if usage_error {
                Err(USAGE.to_owned())
            } else {
                record(only, missing, committed_only)
            }
        }
        Some("check-schema") => match args.get(1) {
            Some(path) if args.len() == 2 => std::fs::read_to_string(path)
                .map_err(|e| format!("{path}: {e}"))
                .and_then(|rng| schema::check(&rng))
                .map(|report| print!("{report}")),
            _ => Err(USAGE.to_owned()),
        },
        Some("oauth-login") => {
            let mut provider = Some(oauth_login::Provider::MetaBrainz);
            let mut out = Some(".env.oauth.json");
            let mut rest = args.iter().skip(1);
            while let Some(arg) = rest.next() {
                match arg.as_str() {
                    "--provider" => {
                        provider = rest.next().and_then(|p| oauth_login::Provider::parse(p));
                    }
                    "--out" => out = rest.next().map(String::as_str),
                    _ => provider = None,
                }
            }
            match (provider, out) {
                (Some(provider), Some(out)) => oauth_login::run(provider, Path::new(out)),
                _ => Err(USAGE.to_owned()),
            }
        }
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{strip_case, strip_supplementary};

    #[test]
    fn strips_supplementary_data_at_any_depth() {
        let mut v = serde_json::json!({
            "name": "X",
            "tags": [{"name": "rock"}],
            "rating": {"value": 4},
            "artists": [{"name": "Y", "genres": [], "annotation": "a"}],
        });
        assert_eq!(strip_supplementary(&mut v), 4);
        assert_eq!(
            v,
            serde_json::json!({"name": "X", "artists": [{"name": "Y"}]})
        );
    }

    #[test]
    fn the_genre_list_of_genre_all_is_kept() {
        let page = serde_json::json!({
            "genre-count": 1,
            "genres": [{"name": "rock", "tags": []}],
        });
        let path = |p: &[&str]| p.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let mut kept = page.clone();
        assert_eq!(strip_case(&path(&["genre", "all"]), &mut kept), 1);
        assert_eq!(
            kept,
            serde_json::json!({"genre-count": 1, "genres": [{"name": "rock"}]})
        );
        // Anywhere else, `genres` is supplementary data.
        let mut other = page;
        assert_eq!(strip_case(&path(&["artist"]), &mut other), 1);
        assert_eq!(other, serde_json::json!({"genre-count": 1}));
    }
}
