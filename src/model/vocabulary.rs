//! Open vocabularies (M4, ADR-007): every enum controlled by MusicBrainz has
//! an `Unknown(String)` variant that keeps and re-serialises the original
//! value, so a new value never breaks decoding.

/// Declares a vocabulary enum with `Unknown(String)`, `as_str`, `FromStr`
/// (infallible), `Display`, `Serialize` and `Deserialize`.
macro_rules! vocabulary {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $value:literal ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $( $(#[$vmeta])* #[doc = concat!("`", $value, "`")] $variant, )+
            /// A value unknown to this version of the crate, kept verbatim.
            Unknown(String),
        }

        impl $name {
            /// The value as sent by MusicBrainz.
            #[must_use]
            pub fn as_str(&self) -> &str {
                match self {
                    $( Self::$variant => $value, )+
                    Self::Unknown(s) => s,
                }
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = ::std::convert::Infallible;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(match s {
                    $( $value => Self::$variant, )+
                    other => Self::Unknown(other.to_owned()),
                })
            }
        }

        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = <::std::borrow::Cow<'de, str>>::deserialize(d)?;
                Ok(match s.parse::<Self>() {
                    Ok(v) => v,
                    Err(never) => match never {},
                })
            }
        }
    };
}

vocabulary! {
    /// Type of an artist.
    pub enum ArtistType {
        Person = "Person",
        Group = "Group",
        Orchestra = "Orchestra",
        Choir = "Choir",
        Character = "Character",
        Other = "Other",
    }
}

vocabulary! {
    /// Gender of an artist.
    pub enum Gender {
        Male = "Male",
        Female = "Female",
        NonBinary = "Non-binary",
        Other = "Other",
        NotApplicable = "Not applicable",
    }
}

vocabulary! {
    /// Type of an area.
    pub enum AreaType {
        Country = "Country",
        Subdivision = "Subdivision",
        County = "County",
        Municipality = "Municipality",
        City = "City",
        District = "District",
        Island = "Island",
    }
}

vocabulary! {
    /// Type of an artist alias.
    pub enum AliasType {
        ArtistName = "Artist name",
        LegalName = "Legal name",
        SearchHint = "Search hint",
    }
}

vocabulary! {
    /// Release-group type, used by the `type=` filter (primary and secondary types).
    pub enum ReleaseGroupType {
        Album = "Album",
        Single = "Single",
        Ep = "EP",
        Broadcast = "Broadcast",
        Other = "Other",
        Compilation = "Compilation",
        Soundtrack = "Soundtrack",
        Spokenword = "Spokenword",
        Interview = "Interview",
        Audiobook = "Audiobook",
        AudioDrama = "Audio drama",
        Live = "Live",
        Remix = "Remix",
        DjMix = "DJ-mix",
        MixtapeStreet = "Mixtape/Street",
        Demo = "Demo",
        FieldRecording = "Field recording",
    }
}

vocabulary! {
    /// Status of a release, used by the `status=` filter.
    pub enum ReleaseStatus {
        Official = "Official",
        Promotion = "Promotion",
        Bootleg = "Bootleg",
        PseudoRelease = "Pseudo-Release",
        Withdrawn = "Withdrawn",
        Expunged = "Expunged",
        Cancelled = "Cancelled",
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn unknown_values_round_trip_verbatim() {
        let v: ArtistType = serde_json::from_str("\"Robot\"").unwrap();
        assert_eq!(v, ArtistType::Unknown("Robot".to_owned()));
        assert_eq!(serde_json::to_string(&v).unwrap(), "\"Robot\"");
        let k: Gender = serde_json::from_str("\"Non-binary\"").unwrap();
        assert_eq!(k, Gender::NonBinary);
        assert_eq!(k.to_string(), "Non-binary");
    }
}
