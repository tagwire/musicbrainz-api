//! Any string, parsed as each identifier or date: never a panic, and what
//! parses is displayed in a form that parses back to the same value.
#![no_main]

use std::fmt::Display;
use std::str::FromStr;

use libfuzzer_sys::fuzz_target;
use musicbrainz_api::ids::{AnyMbid, DiscId, EditorName, Isrc, Iswc, Mbid, Toc};
use musicbrainz_api::model::{
    Artist, CountryCode, LanguageCode, PartialDate, ReleaseStatus, ScriptCode, Timestamp,
};

fn round_trip<T>(s: &str)
where
    T: FromStr + Display + PartialEq + std::fmt::Debug,
{
    if let Ok(value) = s.parse::<T>() {
        let shown = value.to_string();
        match shown.parse::<T>() {
            Ok(back) => assert_eq!(back, value, "{shown:?}"),
            Err(_) => panic!(
                "{}: {shown:?} does not parse back",
                std::any::type_name::<T>()
            ),
        }
    }
}

fuzz_target!(|s: &str| {
    round_trip::<Mbid<Artist>>(s);
    round_trip::<AnyMbid>(s);
    round_trip::<Isrc>(s);
    round_trip::<Iswc>(s);
    round_trip::<DiscId>(s);
    round_trip::<Toc>(s);
    round_trip::<EditorName>(s);
    round_trip::<Timestamp>(s);
    round_trip::<ReleaseStatus>(s);
    // Lenient parsers: no panic is the property.
    let _ = s.parse::<PartialDate>();
    let _ = s.parse::<CountryCode>();
    let _ = s.parse::<LanguageCode>();
    let _ = s.parse::<ScriptCode>();
});
