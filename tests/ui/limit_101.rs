// ADR-017: out-of-range limits are rejected at compile time.
fn main() {
    let _ = musicbrainz_api::query::Limit::of::<101>();
}
