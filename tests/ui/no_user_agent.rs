// A client cannot be built without a User-Agent (typestate).
fn main() {
    let _ = musicbrainz_api_ureq::builder().build();
}
