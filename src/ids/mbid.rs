//! Typed MusicBrainz identifiers.

use std::cmp::Ordering;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

use super::InvalidId;

pub(crate) mod sealed {
    pub trait Sealed {}
}

/// A kind of MusicBrainz object that can be identified by an MBID.
///
/// This trait is sealed: the set of kinds is defined by this crate.
pub trait MbidKind: sealed::Sealed + 'static {
    /// Segment used for this kind in `musicbrainz.org` URLs, e.g. `"release-group"`.
    const URL_SEGMENT: &'static str;
}

/// Declares a kind usable as `Mbid<Kind>`.
macro_rules! mbid_kind {
    ($ty:ty, $segment:literal) => {
        impl $crate::ids::mbid::sealed::Sealed for $ty {}
        impl $crate::ids::MbidKind for $ty {
            const URL_SEGMENT: &'static str = $segment;
        }
    };
}
pub(crate) use mbid_kind;

/// Marker for the MBID of a *track* (a recording's position on a medium).
///
/// Track MBIDs are distinct from recording MBIDs; they are used to browse
/// releases by track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Track {}
mbid_kind!(Track, "track");

/// Marker for the MBID of a user collection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Collection {}
mbid_kind!(Collection, "collection");

/// MusicBrainz identifier of an object of kind `E` (e.g. `Mbid<Artist>`).
///
/// The kind exists only at compile time: an `Mbid<Artist>` cannot be passed
/// where an `Mbid<Release>` is expected. The value is always a valid UUID;
/// an invalid identifier cannot be constructed.
///
/// ```
/// use musicbrainz_api::{ids::Mbid, model::Artist};
///
/// let nirvana: Mbid<Artist> = "5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// let same: Mbid<Artist> = "https://musicbrainz.org/artist/5b11f4ce-a62d-471e-81fc-a69a8278c7da".parse()?;
/// assert_eq!(nirvana, same);
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[repr(transparent)]
pub struct Mbid<E> {
    uuid: Uuid,
    kind: PhantomData<fn() -> E>,
}

impl<E> Mbid<E> {
    /// Wraps a UUID without any check of the object's kind.
    #[must_use]
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self {
            uuid,
            kind: PhantomData,
        }
    }

    /// The underlying UUID.
    #[must_use]
    pub const fn as_uuid(&self) -> &Uuid {
        &self.uuid
    }

    /// Reinterprets this identifier as another kind.
    ///
    /// This is an explicit escape hatch: nothing checks that the object
    /// really is of kind `F`.
    #[must_use]
    pub const fn cast<F>(self) -> Mbid<F> {
        Mbid::from_uuid(self.uuid)
    }

    /// Forgets the kind.
    #[must_use]
    pub const fn erase(self) -> AnyMbid {
        AnyMbid(self.uuid)
    }
}

impl<E: MbidKind> Mbid<E> {
    /// Parses a bare UUID or a MusicBrainz / ListenBrainz URL pointing to an
    /// object of kind `E`.
    ///
    /// # Errors
    ///
    /// Returns [`InvalidId`] if the input is neither a UUID nor such a URL,
    /// or if the URL designates another kind of object.
    pub fn parse(input: &str) -> Result<Self, InvalidId> {
        let input = input.trim();
        if let Ok(uuid) = Uuid::try_parse(input) {
            return Ok(Self::from_uuid(uuid));
        }
        let (segment, uuid) = parse_url(input)?;
        if segment == E::URL_SEGMENT {
            Ok(Self::from_uuid(uuid))
        } else {
            Err(InvalidId::new(
                "mbid",
                format!(
                    "the URL designates a `{segment}`, expected a `{}`",
                    E::URL_SEGMENT
                ),
            ))
        }
    }
}

/// Extracts `(entity segment, uuid)` from a MusicBrainz or ListenBrainz URL.
fn parse_url(input: &str) -> Result<(&str, Uuid), InvalidId> {
    let invalid = || InvalidId::new("mbid", "not a UUID nor a MusicBrainz URL".to_owned());
    let rest = input
        .strip_prefix("https://")
        .or_else(|| input.strip_prefix("http://"))
        .ok_or_else(invalid)?;
    let (host, path) = rest.split_once('/').ok_or_else(invalid)?;
    let host = host.to_ascii_lowercase();
    let known_host = ["musicbrainz.org", "listenbrainz.org"]
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")));
    if !known_host {
        return Err(invalid());
    }
    let path = path.split(['?', '#']).next().unwrap_or_default();
    let mut segments = path.split('/').filter(|s| !s.is_empty());
    let segment = segments.next().ok_or_else(invalid)?;
    let uuid = segments
        .next()
        .and_then(|s| Uuid::try_parse(s).ok())
        .ok_or_else(invalid)?;
    Ok((segment, uuid))
}

impl<E: MbidKind> FromStr for Mbid<E> {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse(s)
    }
}

impl<E> Clone for Mbid<E> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<E> Copy for Mbid<E> {}
impl<E> PartialEq for Mbid<E> {
    fn eq(&self, other: &Self) -> bool {
        self.uuid == other.uuid
    }
}
impl<E> Eq for Mbid<E> {}
impl<E> PartialOrd for Mbid<E> {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl<E> Ord for Mbid<E> {
    fn cmp(&self, other: &Self) -> Ordering {
        self.uuid.cmp(&other.uuid)
    }
}
impl<E> Hash for Mbid<E> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.uuid.hash(state);
    }
}
impl<E> fmt::Display for Mbid<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.uuid.hyphenated(), f)
    }
}
impl<E> fmt::Debug for Mbid<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Mbid({})", self.uuid.hyphenated())
    }
}
impl<E> Serialize for Mbid<E> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.uuid.hyphenated())
    }
}
impl<'de, E> Deserialize<'de> for Mbid<E> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_uuid(deserializer).map(Self::from_uuid)
    }
}

/// An MBID whose kind is not known statically (polymorphic relation targets,
/// type identifiers, mixed results).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnyMbid(Uuid);

impl AnyMbid {
    /// Wraps a UUID.
    #[must_use]
    pub const fn from_uuid(uuid: Uuid) -> Self {
        Self(uuid)
    }

    /// The underlying UUID.
    #[must_use]
    pub const fn as_uuid(&self) -> &Uuid {
        &self.0
    }

    /// Gives this identifier a kind, without any check.
    #[must_use]
    pub const fn cast<E>(self) -> Mbid<E> {
        Mbid::from_uuid(self.0)
    }
}

impl FromStr for AnyMbid {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Uuid::try_parse(s.trim())
            .map(Self)
            .map_err(|_| InvalidId::new("mbid", "not a UUID".to_owned()))
    }
}
impl fmt::Display for AnyMbid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0.hyphenated(), f)
    }
}
impl fmt::Debug for AnyMbid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AnyMbid({})", self.0.hyphenated())
    }
}
impl Serialize for AnyMbid {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(&self.0.hyphenated())
    }
}
impl<'de> Deserialize<'de> for AnyMbid {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserialize_uuid(deserializer).map(Self)
    }
}

fn deserialize_uuid<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Uuid, D::Error> {
    struct UuidVisitor;
    impl serde::de::Visitor<'_> for UuidVisitor {
        type Value = Uuid;
        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a UUID string")
        }
        fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Uuid, E> {
            Uuid::try_parse(v).map_err(E::custom)
        }
    }
    deserializer.deserialize_str(UuidVisitor)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    const NIRVANA: &str = "5b11f4ce-a62d-471e-81fc-a69a8278c7da";

    #[test]
    fn parses_bare_uuid_and_displays_lowercase() {
        let id: Mbid<Track> = NIRVANA.to_uppercase().parse().unwrap();
        assert_eq!(id.to_string(), NIRVANA);
    }

    #[test]
    fn parses_urls_of_the_right_kind_only() {
        let ok: Mbid<Track> = format!("https://beta.musicbrainz.org/track/{NIRVANA}/?x=1#y")
            .parse()
            .unwrap();
        assert_eq!(ok.to_string(), NIRVANA);
        assert!(
            format!("https://musicbrainz.org/artist/{NIRVANA}")
                .parse::<Mbid<Track>>()
                .is_err()
        );
        assert!(
            format!("https://example.org/track/{NIRVANA}")
                .parse::<Mbid<Track>>()
                .is_err()
        );
        assert!("not-a-uuid".parse::<Mbid<Track>>().is_err());
    }

    #[test]
    fn serde_round_trip() {
        let id: Mbid<Track> = NIRVANA.parse().unwrap();
        let json = serde_json::to_string(&id).unwrap();
        assert_eq!(json, format!("\"{NIRVANA}\""));
        assert_eq!(serde_json::from_str::<Mbid<Track>>(&json).unwrap(), id);
    }

    proptest::proptest! {
        #[test]
        fn display_from_str_round_trip(bytes in proptest::array::uniform16(0u8..)) {
            let id: Mbid<Track> = Mbid::from_uuid(Uuid::from_bytes(bytes));
            proptest::prop_assert_eq!(id.to_string().parse::<Mbid<Track>>().unwrap(), id);
        }

        #[test]
        fn parse_never_panics(s in ".*") {
            let _ = s.parse::<Mbid<Track>>();
        }
    }
}
