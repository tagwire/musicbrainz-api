//! Decodes every recorded fixture into its model (05-tests-qualite.md §1):
//! no ignored field, and a JSON → model → JSON → model round trip.
//!
//! Fixtures are not part of the published package (ADR-015); outside the
//! repository this test finds no fixture and checks nothing.
//! Committed fixtures hold CC0 data only; supplementary fields are covered
//! by hand-written examples in the model tests, and by the local-only
//! fixtures of `resources/` when they have been recorded.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests"
)]

use std::path::{Path, PathBuf};

use musicbrainz_api::model::{
    Annotation, Area, Artist, CdStub, Collection, Event, Genre, Instrument, Label, Place,
    Recording, Release, ReleaseGroup, Series, TagName, Url, Work,
};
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

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap()
}

/// The path relative to the crate, with `/` on every OS.
fn name(path: &Path) -> String {
    path.strip_prefix(env!("CARGO_MANIFEST_DIR"))
        .unwrap_or(path)
        .components()
        .map(|c| c.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// Decodes `text`, listing the fields the model ignored.
fn decode_str<T: DeserializeOwned>(text: &str, what: &str) -> (T, Vec<String>) {
    let mut ignored = vec![];
    let de = &mut serde_json::Deserializer::from_str(text);
    let value: T = serde_ignored::deserialize(de, |p| ignored.push(p.to_string()))
        .unwrap_or_else(|e| panic!("{what}: {e}"));
    (value, ignored)
}

/// Vocabulary values unknown to the models (`Unknown(...)` variants): a
/// fixture must have none (05-tests-qualite.md §6).
fn unknown_values<T: std::fmt::Debug>(value: &T) -> Vec<String> {
    let text = format!("{value:?}");
    text.match_indices("Unknown(")
        .filter_map(|(i, _)| text.get(i..).and_then(|rest| rest.split(')').next()))
        .map(|s| format!("{s})"))
        .collect()
}

/// M11 round trip, compared on the decoded values.
fn round_trip<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(value: &T) -> bool {
    let again: T = serde_json::from_str(&serde_json::to_string(value).unwrap()).unwrap();
    again == *value
}

fn check_entities<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(
    dir: &str,
    report: &mut Vec<String>,
) {
    for path in fixtures(dir) {
        let (value, ignored): (T, _) = decode_str(&read(&path), &name(&path));
        if !ignored.is_empty() {
            report.push(format!("{}: ignored {ignored:?}", name(&path)));
        }
        if !round_trip(&value) {
            report.push(format!("{}: round trip differs", name(&path)));
        }
        let unknown = unknown_values(&value);
        if !unknown.is_empty() {
            report.push(format!("{}: unknown values {unknown:?}", name(&path)));
        }
    }
}

/// Browse and search pages: decodes the list under `list_key` as `Vec<T>`.
/// `score` (search) is expected to be outside the entity models.
fn check_lists<T: DeserializeOwned + Serialize + PartialEq + std::fmt::Debug>(
    dir: &str,
    list_key: &str,
    report: &mut Vec<String>,
) {
    for path in fixtures(dir) {
        let page: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
        let list = page
            .get(list_key)
            .unwrap_or_else(|| panic!("{}: no `{list_key}`", name(&path)));
        let (items, ignored): (Vec<T>, _) = decode_str(&list.to_string(), &name(&path));
        let ignored: Vec<_> = ignored
            .into_iter()
            .filter(|p| p.rsplit('.').next() != Some("score"))
            .collect();
        if !ignored.is_empty() {
            report.push(format!("{}: ignored {ignored:?}", name(&path)));
        }
        if !round_trip(&items) {
            report.push(format!("{}: round trip differs", name(&path)));
        }
        let unknown = unknown_values(&items);
        if !unknown.is_empty() {
            report.push(format!("{}: unknown values {unknown:?}", name(&path)));
        }
    }
}

fn check_target<T: DeserializeOwned>(path: &Path, v: &serde_json::Value, report: &mut Vec<String>) {
    let (_, ignored): (T, _) = decode_str(&v.to_string(), &name(path));
    if !ignored.is_empty() {
        report.push(format!(
            "{}: relation target ignored {ignored:?}",
            name(path)
        ));
    }
}

/// Relationship targets are buffered by `Relation`'s decoder, which hides
/// their ignored fields: decode each target again, on its own.
fn check_relation_targets(path: &Path, value: &serde_json::Value, report: &mut Vec<String>) {
    match value {
        serde_json::Value::Object(map) => {
            let target_type = map.get("target-type").and_then(|t| t.as_str());
            if let Some((tt, target)) = target_type.and_then(|tt| map.get(tt).map(|t| (tt, t))) {
                match tt {
                    "area" => check_target::<Area>(path, target, report),
                    "artist" => check_target::<Artist>(path, target, report),
                    "event" => check_target::<Event>(path, target, report),
                    "genre" => check_target::<Genre>(path, target, report),
                    "instrument" => check_target::<Instrument>(path, target, report),
                    "label" => check_target::<Label>(path, target, report),
                    "place" => check_target::<Place>(path, target, report),
                    "recording" => check_target::<Recording>(path, target, report),
                    "release" => check_target::<Release>(path, target, report),
                    "release_group" => check_target::<ReleaseGroup>(path, target, report),
                    "series" => check_target::<Series>(path, target, report),
                    "url" => check_target::<Url>(path, target, report),
                    "work" => check_target::<Work>(path, target, report),
                    other => report.push(format!("{}: unknown target type {other}", name(path))),
                }
            }
            for v in map.values() {
                check_relation_targets(path, v, report);
            }
        }
        serde_json::Value::Array(items) => {
            for v in items {
                check_relation_targets(path, v, report);
            }
        }
        _ => {}
    }
}

#[test]
fn entity_fixtures() {
    let mut report = vec![];
    check_entities::<Artist>("artist", &mut report);
    check_entities::<Release>("release", &mut report);
    check_entities::<ReleaseGroup>("release-group", &mut report);
    check_entities::<Recording>("recording", &mut report);
    check_entities::<Label>("label", &mut report);
    // Phase 2.
    check_entities::<Area>("area", &mut report);
    // Local only (they name their owner).
    check_entities::<Collection>("collection", &mut report);
    check_entities::<Event>("event", &mut report);
    check_entities::<Genre>("genre", &mut report);
    check_entities::<Instrument>("instrument", &mut report);
    check_entities::<Place>("place", &mut report);
    check_entities::<Series>("series", &mut report);
    check_entities::<Work>("work", &mut report);
    check_entities::<Url>("url", &mut report);
    check_lists::<Recording>("isrc", "recordings", &mut report);
    check_lists::<Work>("iswc", "works", &mut report);
    check_lists::<Url>("url-list", "urls", &mut report);
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

#[test]
fn browse_fixtures() {
    let mut report = vec![];
    check_lists::<Artist>("browse-artist", "artists", &mut report);
    check_lists::<Release>("browse-release", "releases", &mut report);
    check_lists::<ReleaseGroup>("browse-release-group", "release-groups", &mut report);
    check_lists::<Recording>("browse-recording", "recordings", &mut report);
    check_lists::<Label>("browse-label", "labels", &mut report);
    check_lists::<Event>("browse-event", "events", &mut report);
    check_lists::<Place>("browse-place", "places", &mut report);
    check_lists::<Work>("browse-work", "works", &mut report);
    check_lists::<Genre>("genre-all", "genres", &mut report);
    check_lists::<Collection>("browse-collection", "collections", &mut report);
    // The page envelope itself, where a `Browsable` entity exists.
    for path in fixtures("browse-artist") {
        let (_, ignored): (Page<Artist>, _) = decode_str(&read(&path), &name(&path));
        if !ignored.is_empty() {
            report.push(format!("{}: page ignored {ignored:?}", name(&path)));
        }
    }
    let genre_pages = fixtures("genre-all");
    assert!(!genre_pages.is_empty(), "no genre-all fixture");
    for path in genre_pages {
        let (page, ignored): (Page<Genre>, _) = decode_str(&read(&path), &name(&path));
        if !ignored.is_empty() || page.items.is_empty() {
            report.push(format!("{}: genre page {ignored:?}", name(&path)));
        }
    }
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

#[test]
fn search_fixtures() {
    let mut report = vec![];
    check_lists::<Artist>("search-artist", "artists", &mut report);
    check_lists::<Release>("search-release", "releases", &mut report);
    check_lists::<ReleaseGroup>("search-release-group", "release-groups", &mut report);
    check_lists::<Recording>("search-recording", "recordings", &mut report);
    check_lists::<Label>("search-label", "labels", &mut report);
    check_lists::<Area>("search-area", "areas", &mut report);
    check_lists::<Event>("search-event", "events", &mut report);
    check_lists::<Instrument>("search-instrument", "instruments", &mut report);
    check_lists::<Place>("search-place", "places", &mut report);
    check_lists::<Series>("search-series", "series", &mut report);
    check_lists::<Work>("search-work", "works", &mut report);
    check_lists::<Url>("search-url", "urls", &mut report);
    check_lists::<CdStub>("search-cdstub", "cdstubs", &mut report);
    check_lists::<Annotation>("search-annotation", "annotations", &mut report);
    check_lists::<TagName>("search-tag", "tags", &mut report);
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

/// The real search decoder (`created`, `count`, scores) on every fixture.
#[test]
fn search_pages_through_the_endpoint() {
    use musicbrainz_api::endpoint::Endpoint;
    use musicbrainz_api::query::{Search, SearchQuery, Searchable};
    use musicbrainz_api::transport::{Headers, RawResponse};

    fn check<E: Searchable>(dir: &str) -> usize {
        let mut n = 0;
        for path in fixtures(dir) {
            let resp = RawResponse::new(200, Headers::new(), std::fs::read(&path).unwrap());
            let page = Search::<E>::new(SearchQuery::raw("x"))
                .parse(resp)
                .unwrap_or_else(|e| panic!("{}: {e}", name(&path)));
            assert!(page.created.is_some(), "{}: no created", name(&path));
            assert!(!page.items.is_empty(), "{}: no items", name(&path));
            assert!(page.items.iter().all(|s| s.score <= 100), "{}", name(&path));
            assert!(
                page.items.first().is_some_and(|s| s.score > 0),
                "{}",
                name(&path)
            );
            n += 1;
        }
        n
    }
    let n = check::<Artist>("search-artist")
        + check::<Release>("search-release")
        + check::<ReleaseGroup>("search-release-group")
        + check::<Recording>("search-recording")
        + check::<Label>("search-label")
        + check::<Area>("search-area")
        + check::<Event>("search-event")
        + check::<Instrument>("search-instrument")
        + check::<Place>("search-place")
        + check::<Series>("search-series")
        + check::<Work>("search-work")
        + check::<Url>("search-url")
        + check::<CdStub>("search-cdstub")
        + check::<Annotation>("search-annotation")
        + check::<TagName>("search-tag");
    // Every `search-*` directory (committed or local) is checked above:
    // none forgotten.
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = std::collections::BTreeSet::new();
    for base in ["tests/fixtures", "resources/fixtures"] {
        if let Ok(entries) = std::fs::read_dir(root.join(base)) {
            dirs.extend(
                entries
                    .filter_map(Result::ok)
                    .map(|d| d.file_name().to_string_lossy().into_owned())
                    .filter(|n| n.starts_with("search-")),
            );
        }
    }
    let all: usize = dirs.iter().map(|d| fixtures(d).len()).sum();
    assert_eq!(n, all);
}

#[test]
fn relation_targets() {
    let mut report = vec![];
    for dir in [
        "artist",
        "release",
        "release-group",
        "recording",
        "label",
        "area",
        "event",
        "instrument",
        "place",
        "series",
        "work",
        "url",
    ] {
        for path in fixtures(dir) {
            let value: serde_json::Value = serde_json::from_str(&read(&path)).unwrap();
            check_relation_targets(&path, &value, &mut report);
        }
    }
    assert!(report.is_empty(), "\n{}", report.join("\n"));
}

/// Committed fixtures must never contain CC BY-NC-SA data (ADR-015).
#[test]
fn committed_fixtures_hold_no_supplementary_data() {
    fn walk(v: &serde_json::Value, found: &mut Vec<String>, path: &str) {
        match v {
            serde_json::Value::Object(map) => {
                for (k, v) in map {
                    let key = k.as_str();
                    let supplementary = [
                        "tags",
                        "genres",
                        "rating",
                        "ratings",
                        "annotation",
                        "user-tags",
                        "user-genres",
                        "user-rating",
                    ];
                    if supplementary.contains(&key) {
                        found.push(format!("{path}.{k}"));
                    }
                    walk(v, found, &format!("{path}.{k}"));
                }
            }
            serde_json::Value::Array(items) => {
                for v in items {
                    walk(v, found, path);
                }
            }
            _ => {}
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let Ok(dirs) = std::fs::read_dir(&root) else {
        return;
    };
    let mut found = vec![];
    for dir in dirs {
        let Ok(files) = std::fs::read_dir(dir.unwrap().path()) else {
            continue;
        };
        for f in files {
            let f = f.unwrap().path();
            if f.extension().is_some_and(|e| e == "json") {
                let mut v: serde_json::Value = serde_json::from_str(&read(&f)).unwrap();
                // The `genres` list of `genre/all` holds the genre entities
                // themselves (core data); their content is still checked.
                if name(&f).contains("/genre-all/") {
                    let list = v.as_object_mut().and_then(|m| m.remove("genres"));
                    walk(&list.unwrap_or_default(), &mut found, &name(&f));
                }
                walk(&v, &mut found, &name(&f));
            }
        }
    }
    assert!(found.is_empty(), "{found:?}");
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
        Error::Status {
            status: 400,
            message,
            help,
            ..
        } => {
            assert!(message.unwrap().contains("not a valid inc parameter"));
            assert!(help.is_some());
        }
        other => unreachable!("{other:?}"),
    }

    // Every recorded error: `*-not-found` is a 404, the others a 400 with
    // the server's message.
    let mut entries: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let body = std::fs::read(&path).unwrap();
        if name.ends_with("-not-found") {
            let err = parse_json::<Artist>(&RawResponse::new(404, Headers::new(), body));
            assert!(err.unwrap_err().is_not_found(), "{name}");
        } else {
            match parse_json::<Artist>(&RawResponse::new(400, Headers::new(), body)).unwrap_err() {
                Error::Status {
                    status: 400,
                    message,
                    ..
                } => assert!(message.is_some(), "{name}"),
                other => unreachable!("{name}: {other:?}"),
            }
        }
    }
}

/// Disc ID answers through the real decoder: the kind follows the keys,
/// and no field is ignored.
#[test]
fn disc_id_fixtures() {
    use musicbrainz_api::endpoint::Endpoint;
    use musicbrainz_api::model::{CdStub, Disc};
    use musicbrainz_api::query::{DiscIdResult, DiscLookup};
    use musicbrainz_api::transport::{Headers, RawResponse};

    let endpoint = DiscLookup::by_disc_id("2y0jFMwYQP7gb9iSUKagmoT6DIw-".parse().unwrap());
    let mut kinds = vec![];
    let mut report = vec![];
    for path in fixtures("discid") {
        let body = read(&path);
        let status = if body.contains("\"error\"") { 404 } else { 200 };
        let result = endpoint
            .parse(RawResponse::new(
                status,
                Headers::new(),
                body.clone().into_bytes(),
            ))
            .unwrap_or_else(|e| panic!("{}: {e}", name(&path)));
        let ignored = match &result {
            DiscIdResult::Disc(_) => decode_str::<Disc>(&body, &name(&path)).1,
            DiscIdResult::CdStub(_) => decode_str::<CdStub>(&body, &name(&path)).1,
            _ => vec![],
        };
        if !ignored.is_empty() {
            report.push(format!("{}: ignored {ignored:?}", name(&path)));
        }
        kinds.push((
            name(&path),
            std::mem::discriminant(&result),
            result.releases().len(),
        ));
    }
    assert!(report.is_empty(), "\n{}", report.join("\n"));
    let kind_of = |file: &str| {
        kinds
            .iter()
            .find(|(n, _, _)| n.ends_with(file))
            .map(|(_, k, n)| (*k, *n))
    };
    if let Some((kind, n)) = kind_of("discid/nevermind.json") {
        assert_eq!(
            kind,
            std::mem::discriminant(&DiscIdResult::Disc(
                serde_json::from_str(
                    r#"{"id": "2y0jFMwYQP7gb9iSUKagmoT6DIw-", "sectors": 1, "offset-count": 0}"#
                )
                .unwrap()
            ))
        );
        assert!(n > 0);
        assert_eq!(
            kind_of("discid/fuzzy-toc.json").unwrap().0,
            std::mem::discriminant(&DiscIdResult::Fuzzy(vec![]))
        );
        assert_eq!(
            kind_of("discid/unknown-no-cdstubs.json").unwrap().0,
            std::mem::discriminant(&DiscIdResult::NoMatch)
        );
    }
    // Local only (CD stubs are not core data): checked when present.
    if let Some((kind, n)) = kind_of("discid/cdstub-nevermind.json") {
        assert_ne!(kind, std::mem::discriminant(&DiscIdResult::NoMatch));
        assert_eq!(n, 0);
    }
}
