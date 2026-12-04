// ADR-013: `Artist` cannot be browsed by `Genre`; the message names both.
use musicbrainz_api::prelude::*;
use musicbrainz_api::model::Genre;

fn main() {
    let client = musicbrainz_api_ureq::builder()
        .user_agent(UserAgent::new("T", "1", Contact::email("t@example.org")).unwrap())
        .build()
        .unwrap();
    let rock: Mbid<Genre> = "0e3fc579-2d24-4f20-9dae-736e1ec78798".parse().unwrap();
    let _ = client.browse::<Artist>().by(rock);
}
