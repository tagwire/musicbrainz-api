//! Artist credits.

use serde::{Deserialize, Serialize};

use super::Artist;

/// One artist of an artist credit, with the name credited and the phrase
/// joining it to the next one (`" & "`, `" feat. "`…).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct ArtistCredit {
    /// Name as credited (may differ from the artist's name).
    pub name: String,
    /// Phrase after this artist; empty for the last one.
    #[serde(default)]
    pub joinphrase: String,
    /// The artist.
    pub artist: Artist,
}

/// The full credit as displayed: names joined by their join phrases.
///
/// ```
/// # use musicbrainz_api::model::{ArtistCredit, credit_string};
/// let credit: Vec<ArtistCredit> = serde_json::from_str(r#"[
///   {"name": "Simon", "joinphrase": " & ", "artist": {"id": "00000000-0000-4000-8000-000000000001", "name": "Paul Simon", "sort-name": "Simon, Paul"}},
///   {"name": "Garfunkel", "joinphrase": "", "artist": {"id": "00000000-0000-4000-8000-000000000002", "name": "Art Garfunkel", "sort-name": "Garfunkel, Art"}}
/// ]"#).unwrap();
/// assert_eq!(credit_string(&credit), "Simon & Garfunkel");
/// ```
#[must_use]
pub fn credit_string(credit: &[ArtistCredit]) -> String {
    credit
        .iter()
        .flat_map(|c| [c.name.as_str(), c.joinphrase.as_str()])
        .collect()
}
