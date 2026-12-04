// A client cannot be built without a transport (typestate).
use musicbrainz_api::ClientBuilder;
use musicbrainz_api::config::{Contact, UserAgent};

fn main() {
    let ua = UserAgent::new("Test", "1", Contact::email("t@example.org")).unwrap();
    let _ = ClientBuilder::blocking().user_agent(ua).build();
}
