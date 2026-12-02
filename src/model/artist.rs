//! Artist, area and genre.

use serde::{Deserialize, Serialize};

use super::common::{Alias, GenreTag, LifeSpan, Rating, Tag, UserGenre, UserRating, UserTag};
use super::de::empty_as_none;
use super::{
    AreaType, ArtistType, CountryCode, Gender, Recording, Relation, Release, ReleaseGroup, Work,
};
use crate::ids::{AnyMbid, Mbid, mbid::mbid_kind};

/// An artist: person, group, orchestra, choir, character…
///
/// Fields that depend on an include are `None` when it was not requested,
/// and `Some(vec![])` when it was requested but is empty (M2).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Artist {
    /// MBID.
    pub id: Mbid<Artist>,
    /// Name.
    pub name: String,
    /// Sort name, e.g. `Beatles, The`.
    pub sort_name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Artist type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ArtistType>,
    /// MBID of the artist type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// Gender (persons only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender: Option<Gender>,
    /// MBID of the gender.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gender_id: Option<AnyMbid>,
    /// Country code of the main area.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub country: Option<CountryCode>,
    /// Main area.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub area: Option<Area>,
    /// Area where the artist began (birth, formation).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub begin_area: Option<Area>,
    /// Area where the artist ended (death, dissolution).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_area: Option<Area>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// IPI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ipis: Option<Vec<String>>,
    /// ISNI codes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isnis: Option<Vec<String>>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Average rating (`inc=ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rating: Option<Rating>,
    /// The authenticated user's own rating (`inc=user-ratings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_rating: Option<UserRating>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Recordings (`inc=recordings`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recordings: Option<Vec<Recording>>,
    /// Releases (`inc=releases`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub releases: Option<Vec<Release>>,
    /// Release groups (`inc=release-groups`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_groups: Option<Vec<ReleaseGroup>>,
    /// Works (`inc=works`; capped at 25, browse for more).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works: Option<Vec<Work>>,
    /// Relationships (`inc=*-rels`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Artist, "artist");

/// An area: country, subdivision, city…
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[non_exhaustive]
pub struct Area {
    /// MBID.
    pub id: Mbid<Area>,
    /// Name.
    pub name: String,
    /// Sort name.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub sort_name: Option<String>,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Area type (`type`).
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<AreaType>,
    /// MBID of the area type.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub type_id: Option<AnyMbid>,
    /// ISO 3166-1 codes (countries).
    #[serde(
        rename = "iso-3166-1-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_1_codes: Option<Vec<String>>,
    /// ISO 3166-2 codes (subdivisions).
    #[serde(
        rename = "iso-3166-2-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_2_codes: Option<Vec<String>>,
    /// ISO 3166-3 codes (former countries).
    #[serde(
        rename = "iso-3166-3-codes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub iso_3166_3_codes: Option<Vec<String>>,
    /// Begin and end dates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life_span: Option<LifeSpan>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
    /// Tags (`inc=tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<Tag>>,
    /// The authenticated user's own tags (`inc=user-tags`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_tags: Option<Vec<UserTag>>,
    /// Genres (`inc=genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub genres: Option<Vec<GenreTag>>,
    /// The authenticated user's own genres (`inc=user-genres`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_genres: Option<Vec<UserGenre>>,
    /// Relationships (`inc=*-rels`; `relation-list` in search results).
    #[serde(
        default,
        alias = "relation-list",
        deserialize_with = "super::relation::relations_or_groups",
        skip_serializing_if = "Option::is_none"
    )]
    pub relations: Option<Vec<Relation>>,
}
mbid_kind!(Area, "area");

/// A genre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct Genre {
    /// MBID.
    pub id: Mbid<Genre>,
    /// Name.
    pub name: String,
    /// Disambiguation comment.
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub disambiguation: Option<String>,
    /// Aliases (`inc=aliases`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub aliases: Option<Vec<Alias>>,
    /// Annotation (`inc=annotation`).
    #[serde(
        default,
        deserialize_with = "empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    pub annotation: Option<String>,
}
mbid_kind!(Genre, "genre");

#[cfg(test)]
mod tests {
    //! Supplementary fields (tags, genres, ratings, annotation) are CC BY-NC-SA
    //! data: they are never committed as recorded fixtures (ADR-015, option B),
    //! so their decoding is covered by these hand-written examples.
    #![allow(
        clippy::unwrap_used,
        clippy::float_cmp,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;

    const SUPPLEMENTARY: &str = r#"{
        "id": "00000000-0000-4000-8000-000000000001",
        "name": "Example Band",
        "sort-name": "Band, Example",
        "tags": [{"name": "noise", "count": 3}, {"name": "shoegaze", "count": -1}],
        "genres": [{"id": "00000000-0000-4000-8000-0000000000aa", "name": "noise rock",
                    "disambiguation": "", "count": 2}],
        "rating": {"value": 4.5, "votes-count": 12},
        "annotation": "Line one.\nLine two."
    }"#;

    /// The user's own votes, in the shape `musicbrainz-server` serializes
    /// them (`Serializer/JSON/2/Utils.pm`): upvoted tags and genres only,
    /// a 0–100 rating, `null` when not rated.
    #[test]
    fn decodes_the_users_own_tags_genres_and_rating() {
        let json = r#"{
            "id": "00000000-0000-4000-8000-000000000001",
            "name": "Example Band", "sort-name": "Band, Example",
            "user-tags": [{"name": "noise"}],
            "user-genres": [{"id": "00000000-0000-4000-8000-0000000000aa",
                             "name": "noise rock", "disambiguation": ""}],
            "user-rating": {"value": 80}
        }"#;
        let a: Artist = serde_json::from_str(json).unwrap();
        assert_eq!(a.user_tags.as_ref().unwrap()[0].name, "noise");
        let genre = &a.user_genres.as_ref().unwrap()[0];
        assert_eq!(
            (genre.name.as_str(), &genre.disambiguation),
            ("noise rock", &None)
        );
        assert_eq!(a.user_rating.unwrap().value, Some(80));
        // Round trip.
        let back: Artist = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
        assert_eq!(back, a);

        let unrated: Artist = serde_json::from_str(
            r#"{"id": "00000000-0000-4000-8000-000000000001", "name": "N",
                "sort-name": "N", "user-rating": {"value": null}}"#,
        )
        .unwrap();
        assert_eq!(unrated.user_rating.unwrap().value, None);
    }

    #[test]
    fn decodes_supplementary_fields() {
        let a: Artist = serde_json::from_str(SUPPLEMENTARY).unwrap();
        let tags = a.tags.as_ref().unwrap();
        assert_eq!((tags[0].name.as_str(), tags[1].count), ("noise", -1));
        let genre = &a.genres.as_ref().unwrap()[0];
        assert_eq!(
            (genre.name.as_str(), genre.count, &genre.disambiguation),
            ("noise rock", 2, &None)
        );
        let rating = a.rating.as_ref().unwrap();
        assert_eq!((rating.value, rating.votes_count), (Some(4.5), 12));
        assert_eq!(a.annotation.as_deref(), Some("Line one.\nLine two."));
        let again: Artist = serde_json::from_str(&serde_json::to_string(&a).unwrap()).unwrap();
        assert_eq!(again, a);
    }

    #[test]
    fn requested_but_empty_is_distinct_from_not_requested() {
        let none: Artist = serde_json::from_str(
            r#"{"id": "00000000-0000-4000-8000-000000000001", "name": "X", "sort-name": "X"}"#,
        )
        .unwrap();
        assert_eq!(
            (none.tags, none.rating, none.annotation),
            (None, None, None)
        );
        let empty: Artist = serde_json::from_str(
            r#"{"id": "00000000-0000-4000-8000-000000000001", "name": "X", "sort-name": "X",
                "tags": [], "rating": {"value": null, "votes-count": 0}, "annotation": ""}"#,
        )
        .unwrap();
        assert_eq!(empty.tags, Some(vec![]));
        assert_eq!(empty.rating.unwrap().value, None);
        // An empty annotation means "none" (M3).
        assert_eq!(empty.annotation, None);
    }
}
