// ADR-013: exactly one `by` per browse.
use musicbrainz_api::prelude::*;

fn main() {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("T", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap();
    let usa: Mbid<Area> = "489ce91b-6658-3307-9877-795b68554c98".parse().unwrap();
    let _ = client.browse::<Artist>().by(usa).by(usa);
}
