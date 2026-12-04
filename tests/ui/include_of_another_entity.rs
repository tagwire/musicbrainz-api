// ADR-006: an include of another entity does not compile.
use musicbrainz_api::prelude::*;
use musicbrainz_api::query::ReleaseInc;

fn main() {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("T", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap();
    let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse().unwrap();
    let _ = client.lookup(nirvana).with(ReleaseInc::Labels);
}
