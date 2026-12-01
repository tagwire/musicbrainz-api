//! Decodes every recorded fixture into its model (05-tests-qualite.md §1):
//! no ignored field, and a JSON → model → JSON → model round trip.
//!
//! Fixtures are not part of the published package (ADR-015); outside the
//! repository this test finds no fixture and checks nothing.
//! Committed fixtures hold CC0 data only; supplementary fields are covered
//! by hand-written examples in the model tests, and by the local-only
//! fixtures of `resources/` when they have been recorded.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::path::{Path, PathBuf};

use musicbrainz_api::model::Artist;
use musicbrainz_api::query::Page;
use serde::Serialize;
use serde::de::DeserializeOwned;

/// Committed fixtures (`tests/fixtures/`, CC0) and, when present, the
/// local-only ones (`resources/fixtures/`, CC BY-NC-SA, git-ignored).
fn fixtures(dir: &str) -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for base in ["tests/fixtures", "resources/fixtures"] {
        let Ok(entries) = std::fs::read_dir(root.join(base).join(dir)) else {
            continue;
        };
        files.extend(
            entries
                .map(|e| e.unwrap().path())
                .filter(|p| p.extension().is_some_and(|e| e == "json")),
        );
    }
    files.sort();
    files
}

/// Decodes `path`, listing the fields the model ignored.
fn decode<T: DeserializeOwned>(path: &Path) -> (T, Vec<String>) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut ignored = vec![];
    let de = &mut serde_json::Deserializer::from_str(&text);
    let value: T = serde_ignored::deserialize(de, |p| ignored.push(p.to_string()))
        .unwrap_or_else(|e| unreachable!("{}: {e}", path.display()));
    (value, ignored)
}

fn check_all<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(dir: &str) {
    let mut report = vec![];
    for path in fixtures(dir) {
        let (value, ignored): (T, _) = decode(&path);
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if !ignored.is_empty() {
            report.push(format!("{name}: ignored {ignored:?}"));
        }
        // M11 round trip, compared on the decoded values.
        let json = serde_json::to_string(&value).unwrap();
        let again: T = serde_json::from_str(&json).unwrap();
        if again != value {
            report.push(format!("{name}: round trip differs"));
        }
    }
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

#[test]
fn artist_fixtures() {
    check_all::<Artist>("artist");
}

#[test]
fn browse_artist_fixtures() {
    check_all::<Page<Artist>>("browse-artist");
}

/// Recorded error bodies are mapped from the status first, then the body.
#[test]
fn error_fixtures() {
    use musicbrainz_api::Error;
    use musicbrainz_api::endpoint::parse_json;
    use musicbrainz_api::transport::{Headers, RawResponse};

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/errors");
    let Ok(not_found) = std::fs::read(root.join("artist-not-found.json")) else {
        return; // outside the repository
    };
    let resp = RawResponse::new(404, Headers::new(), not_found);
    assert!(parse_json::<Artist>(&resp).unwrap_err().is_not_found());

    let bad = std::fs::read(root.join("artist-invalid-inc.json")).unwrap();
    match parse_json::<Artist>(&RawResponse::new(400, Headers::new(), bad)).unwrap_err() {
        Error::BadRequest { message, help } => {
            assert!(message.unwrap().contains("not a valid inc parameter"));
            assert!(help.is_some());
        }
        other => unreachable!("{other:?}"),
    }
}
