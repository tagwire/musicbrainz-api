// An `Mbid<Artist>` is not an `Mbid<Area>`.
use musicbrainz_api::ids::Mbid;
use musicbrainz_api::model::{Area, Artist};

fn main() {
    let artist: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let _area: Mbid<Area> = artist;
}
