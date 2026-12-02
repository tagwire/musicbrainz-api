//! Any bytes, decoded as each model: never a panic, and whatever decodes
//! serialises to JSON that decodes again.
#![no_main]

use libfuzzer_sys::fuzz_target;
use musicbrainz_api::model::{
    Area, Artist, CdStub, Collection, Disc, Event, Genre, Instrument, Label, Medium, PartialDate,
    Place, Recording, Relation, Release, ReleaseGroup, Series, Timestamp, Track, Url, Work,
};
use serde::{Serialize, de::DeserializeOwned};

fn check<T: DeserializeOwned + Serialize>(data: &[u8]) {
    if let Ok(value) = serde_json::from_slice::<T>(data) {
        let json = serde_json::to_vec(&value).expect("a decoded value serialises");
        if let Err(e) = serde_json::from_slice::<T>(&json) {
            panic!(
                "{}: re-decoding {} failed: {e}",
                std::any::type_name::<T>(),
                String::from_utf8_lossy(&json)
            );
        }
    }
}

fuzz_target!(|data: &[u8]| {
    check::<Artist>(data);
    check::<Release>(data);
    check::<ReleaseGroup>(data);
    check::<Recording>(data);
    check::<Label>(data);
    check::<Work>(data);
    check::<Area>(data);
    check::<Place>(data);
    check::<Event>(data);
    check::<Instrument>(data);
    check::<Series>(data);
    check::<Url>(data);
    check::<Genre>(data);
    check::<Collection>(data);
    check::<CdStub>(data);
    check::<Disc>(data);
    check::<Medium>(data);
    check::<Track>(data);
    check::<Relation>(data);
    check::<PartialDate>(data);
    check::<Timestamp>(data);
});
