//! Decodes every recorded fixture into its model (05-tests-qualite.md §1):
//! no ignored field, and a JSON → model → JSON → model round trip.
//!
//! Fixtures are not part of the published package (ADR-015); outside the
//! repository this test finds no fixture and checks nothing.
#![allow(clippy::unwrap_used, clippy::expect_used, reason = "tests")]

use std::path::{Path, PathBuf};

use musicbrainz_api::model::Artist;
use musicbrainz_api::query::Page;
use serde::Serialize;
use serde::de::DeserializeOwned;

fn fixtures(dir: &str) -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(dir);
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return vec![];
    };
    let mut files: Vec<_> = entries
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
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
