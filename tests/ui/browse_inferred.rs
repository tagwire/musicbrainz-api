// ADR-013: no type annotation needed in everyday use (this file compiles).
use musicbrainz_api::prelude::*;

fn main() {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("T", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap();
    let usa = "489ce91b-6658-3307-9877-795b68554c98".parse::<Mbid<Area>>().unwrap();
    let _builder = client.browse::<Artist>().by(usa).limit(Limit::of::<10>());
}
