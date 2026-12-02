//! `cargo xtask check-schema <mmd.rng>`: compares the entities of the
//! MusicBrainz XML schema (`mmd-schema`, Relax NG) with the fields of our
//! models, and reports what the schema has and the models lack.
//!
//! The schema is a checklist, not a source of code: the JSON differs from
//! the XML in shape, so XML names go through `json_key` (a rule for
//! `X-list` plus a few exceptions). The schema enumerates almost no
//! vocabulary (types are free text), so only fields are compared.
//!
//! Our models' fields are read from serde itself: a derived `Deserialize`
//! hands its field names to `deserialize_struct`, which a probe captures.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use musicbrainz_api::model::{
    Alias, Annotation, Area, Artist, CdStub, Collection, Disc, Event, Genre, Instrument, Label,
    LabelInfo, Medium, Place, Recording, Relation, Release, ReleaseEvent, ReleaseGroup, Series,
    Track, Url, Work,
};
use serde::de::{self, DeserializeOwned, Deserializer, Visitor};

/// Field names of a model, as its `Deserialize` declares them; `None` for
/// a hand-written `Deserialize` that does not declare a struct.
pub fn fields_of<T: DeserializeOwned>() -> Option<BTreeSet<&'static str>> {
    let mut found = None;
    let _ = T::deserialize(Probe(&mut found));
    found.map(|f: &[&str]| f.iter().copied().collect())
}

struct Probe<'a>(&'a mut Option<&'static [&'static str]>);

#[derive(Debug)]
struct Stop;

impl std::fmt::Display for Stop {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("probe")
    }
}

impl std::error::Error for Stop {}

impl de::Error for Stop {
    fn custom<T: std::fmt::Display>(_: T) -> Self {
        Self
    }
}

impl<'de> Deserializer<'de> for Probe<'_> {
    type Error = Stop;

    fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
        Err(Stop)
    }

    fn deserialize_struct<V: Visitor<'de>>(
        self,
        _: &'static str,
        fields: &'static [&'static str],
        _: V,
    ) -> Result<V::Value, Stop> {
        *self.0 = Some(fields);
        Err(Stop)
    }

    serde::forward_to_deserialize_any! {
        bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
        bytes byte_buf option unit unit_struct newtype_struct seq tuple
        tuple_struct map enum identifier ignored_any
    }
}

/// JSON key of an XML attribute or element name.
fn json_key(xml: &str) -> String {
    let fixed = match xml {
        "alias-list" => "aliases",
        "medium-list" => "media",
        "label-info-list" => "label-info",
        "series-list" => "series",
        "relation-list" => "relations",
        "nonmb-track-list" => "tracks",
        "work-attribute-list" => "attributes",
        _ => "",
    };
    if !fixed.is_empty() {
        return fixed.to_owned();
    }
    match xml.strip_suffix("-list") {
        Some(stem) => format!("{stem}s"),
        None => xml.to_owned(),
    }
}

/// Entities compared: schema define → model fields.
fn entities() -> Vec<(&'static str, Option<BTreeSet<&'static str>>)> {
    vec![
        ("def_artist-element", fields_of::<Artist>()),
        ("def_release-element", fields_of::<Release>()),
        ("def_release-group-element", fields_of::<ReleaseGroup>()),
        ("def_recording-element", fields_of::<Recording>()),
        ("def_label-element", fields_of::<Label>()),
        ("def_work-element", fields_of::<Work>()),
        ("def_area-element", fields_of::<Area>()),
        ("def_place-element", fields_of::<Place>()),
        ("def_instrument-element", fields_of::<Instrument>()),
        ("def_series-element", fields_of::<Series>()),
        ("def_event-element", fields_of::<Event>()),
        ("def_url-element", fields_of::<Url>()),
        ("def_genre-element", fields_of::<Genre>()),
        ("def_collection", fields_of::<Collection>()),
        ("def_disc-element", fields_of::<Disc>()),
        ("def_cdstub", fields_of::<CdStub>()),
        ("def_medium", fields_of::<Medium>()),
        ("def_track", fields_of::<Track>()),
        ("def_alias", fields_of::<Alias>()),
        ("def_relation-element", fields_of::<Relation>()),
        ("def_label-info", fields_of::<LabelInfo>()),
        ("def_release-event-element", fields_of::<ReleaseEvent>()),
        ("def_annotation", fields_of::<Annotation>()),
    ]
}

/// Schema names left out on purpose: (define, or `*` for any; name; why).
const ACCEPTED: &[(&str, &str, &str)] = &[
    ("*", "puids", "PUIDs were retired in 2013"),
    ("*", "user-tags", "authenticated includes come in phase 3"),
    ("*", "user-genres", "authenticated includes come in phase 3"),
    ("*", "user-rating", "authenticated includes come in phase 3"),
    (
        "def_release-element",
        "collections",
        "collections holding the release: not modelled yet",
    ),
    ("*", "ipi", "the JSON sends only the `ipis` list"),
    (
        "def_work-element",
        "iswc",
        "the JSON sends only the `iswcs` list",
    ),
    ("def_work-element", "artist-credit", "not sent in JSON"),
    (
        "def_release-group-element",
        "type",
        "the JSON sends `primary-type` and `secondary-types`",
    ),
    (
        "def_genre-element",
        "count",
        "only on genres applied to an entity (`GenreTag`)",
    ),
    (
        "def_genre-element",
        "relations",
        "a genre lookup returns no include",
    ),
    ("def_collection", "description", "not sent in JSON"),
    (
        "def_collection",
        "*s",
        "the content is browsed, not decoded with the collection",
    ),
];

/// The reason a schema name is left out, if it is.
fn accepted(define: &str, key: &str) -> Option<&'static str> {
    ACCEPTED
        .iter()
        .find(|(d, name, _)| {
            (*d == "*" || *d == define) && (*name == key || (*name == "*s" && key.ends_with('s')))
        })
        .map(|(_, _, why)| *why)
}

/// The XML attribute and child element names of each `define`.
struct Schema<'a> {
    defines: BTreeMap<&'a str, roxmltree::Node<'a, 'a>>,
}

impl<'a> Schema<'a> {
    fn new(doc: &'a roxmltree::Document<'a>) -> Self {
        let defines = doc
            .descendants()
            .filter(|n| n.has_tag_name("define"))
            .filter_map(|n| n.attribute("name").map(|name| (name, n)))
            .collect();
        Self { defines }
    }

    /// Names directly under the element that `define` declares.
    fn names(&self, define: &str) -> Option<BTreeSet<String>> {
        let node = self.defines.get(define)?;
        let element = node.children().find(|n| n.has_tag_name("element"))?;
        let mut names = BTreeSet::new();
        self.collect(element, &mut names, 0);
        Some(names)
    }

    fn collect(&self, node: roxmltree::Node<'_, '_>, names: &mut BTreeSet<String>, depth: u8) {
        if depth > 16 {
            return;
        }
        for child in node.children().filter(roxmltree::Node::is_element) {
            match child.tag_name().name() {
                "attribute" | "element" => {
                    if let Some(name) = child.attribute("name") {
                        names.insert(name.to_owned());
                    }
                }
                "ref" => {
                    let Some(target) = child.attribute("name") else {
                        continue;
                    };
                    if target.ends_with("_extension") {
                        continue;
                    }
                    let Some(def) = self.defines.get(target) else {
                        continue;
                    };
                    // A define that is an element contributes its name; any
                    // other is a group whose content is inlined.
                    match def.children().find(roxmltree::Node::is_element) {
                        Some(e) if e.has_tag_name("element") && e.attribute("name").is_some() => {
                            names.insert(e.attribute("name").unwrap_or_default().to_owned());
                        }
                        _ => self.collect(*def, names, depth.saturating_add(1)),
                    }
                }
                _ => self.collect(child, names, depth.saturating_add(1)),
            }
        }
    }
}

/// The report, in Markdown; `Err` when the schema cannot be read.
pub fn check(rng: &str) -> Result<String, String> {
    let doc = roxmltree::Document::parse(rng).map_err(|e| format!("invalid schema: {e}"))?;
    let schema = Schema::new(&doc);
    let mut report = String::new();
    let mut gaps = 0usize;
    let mut accepted_gaps = BTreeSet::new();
    for (define, fields) in entities() {
        let Some(xml) = schema.names(define) else {
            let _ = writeln!(report, "- `{define}`: not found in the schema");
            gaps = gaps.saturating_add(1);
            continue;
        };
        let Some(fields) = fields else {
            let _ = writeln!(
                report,
                "- `{define}`: not compared (hand-written `Deserialize`)"
            );
            continue;
        };
        let mut missing = vec![];
        for key in xml.iter().map(|x| json_key(x)) {
            if fields.contains(key.as_str()) {
                continue;
            }
            match accepted(define, &key) {
                Some(why) => {
                    accepted_gaps.insert(format!("`{define}` `{key}`: {why}"));
                }
                None => missing.push(key),
            }
        }
        if !missing.is_empty() {
            gaps = gaps.saturating_add(missing.len());
            let _ = writeln!(report, "- `{define}`: {}", missing.join(", "));
        }
    }
    let mut out =
        format!("## Schema check (mmd-schema)\n\n{gaps} schema name(s) without a model field.\n\n");
    out.push_str(&report);
    if !accepted_gaps.is_empty() {
        out.push_str("\nLeft out on purpose:\n\n");
        for line in accepted_gaps {
            let _ = writeln!(out, "- {line}");
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_keys() {
        assert_eq!(json_key("alias-list"), "aliases");
        assert_eq!(json_key("release-group-list"), "release-groups");
        assert_eq!(json_key("iso-3166-1-code-list"), "iso-3166-1-codes");
        assert_eq!(json_key("medium-list"), "media");
        assert_eq!(json_key("sort-name"), "sort-name");
    }

    #[test]
    fn model_fields_come_from_serde() {
        let artist = fields_of::<Artist>().unwrap_or_default();
        assert!(artist.contains("sort-name") && artist.contains("life-span"));
        // `serde(from)`: the wire struct's fields.
        let collection = fields_of::<Collection>().unwrap_or_default();
        assert!(collection.contains("release-count"));
    }

    #[test]
    fn schema_names_resolve_refs_and_groups() {
        let rng = r#"<grammar xmlns="http://relaxng.org/ns/structure/1.0">
            <define name="def_thing"><element name="thing">
                <optional><attribute name="id"><text/></attribute></optional>
                <ref name="def_group"/>
                <ref name="def_thing_extension"/>
                <zeroOrMore><ref name="def_alias-list"/></zeroOrMore>
            </element></define>
            <define name="def_group"><optional><element name="sort-name"><text/></element></optional></define>
            <define name="def_thing_extension"><element name="ignored"><text/></element></define>
            <define name="def_alias-list"><element name="alias-list"><text/></element></define>
        </grammar>"#;
        let doc = roxmltree::Document::parse(rng).unwrap_or_else(|e| panic!("{e}"));
        let names = Schema::new(&doc).names("def_thing").unwrap_or_default();
        let names: Vec<_> = names.iter().map(String::as_str).collect();
        assert_eq!(names, ["alias-list", "id", "sort-name"]);
    }
}
