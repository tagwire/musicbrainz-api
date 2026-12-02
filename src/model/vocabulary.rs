//! Open vocabularies (M4, ADR-007): every enum controlled by MusicBrainz has
//! an `Unknown(String)` variant that keeps and re-serialises the original
//! value, so a new value never breaks decoding.
//!
//! Known values are matched case-insensitively and serialised with the
//! canonical case of the database.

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
                // Case-insensitive: search results send some values in
                // lowercase (e.g. gender "female").
                $( if s.eq_ignore_ascii_case($value) {
                    return Ok(Self::$variant);
                } )+
                Ok(Self::Unknown(s.to_owned()))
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
        LabelName = "Label name",
        ReleaseGroupName = "Release group name",
        ReleaseName = "Release name",
        RecordingName = "Recording name",
        WorkName = "Work name",
        AreaName = "Area name",
        FormalName = "Formal name",
        PlaceName = "Place name",
        EventName = "Event name",
        SeriesName = "Series name",
        InstrumentName = "Instrument name",
        BrandName = "Brand name",
        GenreName = "Genre name",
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

vocabulary! {
    /// Primary type of a release group.
    pub enum ReleaseGroupPrimaryType {
        Album = "Album",
        Single = "Single",
        Ep = "EP",
        Broadcast = "Broadcast",
        Other = "Other",
    }
}

vocabulary! {
    /// Secondary type of a release group.
    pub enum ReleaseGroupSecondaryType {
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
    /// Packaging of a release.
    pub enum Packaging {
        Book = "Book",
        Box = "Box",
        CardboardPaperSleeve = "Cardboard/Paper Sleeve",
        CassetteCase = "Cassette Case",
        ClamshellCase = "Clamshell Case",
        Digibook = "Digibook",
        Digifile = "Digifile",
        Digipak = "Digipak",
        DiscboxSlider = "Discbox Slider",
        Fatbox = "Fatbox",
        GatefoldCover = "Gatefold Cover",
        JewelCase = "Jewel Case",
        KeepCase = "Keep Case",
        Longbox = "Longbox",
        MetalTin = "Metal Tin",
        PlasticSleeve = "Plastic Sleeve",
        Slidepack = "Slidepack",
        SlimJewelCase = "Slim Jewel Case",
        Slipcase = "Slipcase",
        SnapCase = "Snap Case",
        SnapPack = "SnapPack",
        SuperJewelBox = "Super Jewel Box",
        Other = "Other",
        None = "None",
    }
}

vocabulary! {
    /// Data quality of a release.
    pub enum DataQuality {
        Low = "low",
        Normal = "normal",
        High = "high",
    }
}

vocabulary! {
    /// Format of a medium (the list of the MusicBrainz server's test
    /// database; the vocabulary stays open).
    pub enum MediumFormat {
        Cd = "CD",
        CdR = "CD-R",
        EnhancedCd = "Enhanced CD",
        Hdcd = "HDCD",
        Sacd = "SACD",
        DigitalMedia = "Digital Media",
        Vinyl = "Vinyl",
        Vinyl7 = "7\" Vinyl",
        Vinyl10 = "10\" Vinyl",
        Vinyl12 = "12\" Vinyl",
        Cassette = "Cassette",
        Dvd = "DVD",
        DvdAudio = "DVD-Audio",
        DvdVideo = "DVD-Video",
        BluRay = "Blu-ray",
        Vhs = "VHS",
        MiniDisc = "MiniDisc",
        DualDisc = "DualDisc",
        LaserDisc = "LaserDisc",
        Cartridge = "Cartridge",
        ReelToReel = "Reel-to-reel",
        Dat = "DAT",
        WaxCylinder = "Wax Cylinder",
        PianoRoll = "Piano Roll",
        Dcc = "DCC",
        HdDvd = "HD-DVD",
        Vcd = "VCD",
        Svcd = "SVCD",
        Betamax = "Betamax",
        UsbFlashDrive = "USB Flash Drive",
        SlotMusic = "slotMusic",
        Umd = "UMD",
        Cd8cm = "8cm CD",
        BluSpecCd = "Blu-spec CD",
        ShmCd = "SHM-CD",
        Hqcd = "HQCD",
        HybridSacd = "Hybrid SACD",
        CdG = "CD+G",
        Cd8cmG = "8cm CD+G",
        Cdv = "CDV",
        DataCd = "Data CD",
        DtsCd = "DTS CD",
        Playbutton = "Playbutton",
        MusicCard = "Music Card",
        DvdPlus = "DVDplus",
        VinylDisc = "VinylDisc",
        Floppy35 = "3.5\" Floppy Disk",
        EdisonDiamondDisc = "Edison Diamond Disc",
        FlexiDisc = "Flexi-disc",
        FlexiDisc7 = "7\" Flexi-disc",
        Shellac = "Shellac",
        Shellac10 = "10\" Shellac",
        Shellac12 = "12\" Shellac",
        Shellac7 = "7\" Shellac",
        ShmSacd = "SHM-SACD",
        PatheDisc = "Pathé disc",
        Vhd = "VHD",
        Ced = "CED",
        CopyControlCd = "Copy Control CD",
        Other = "Other",
    }
}

vocabulary! {
    /// Type of a label.
    pub enum LabelType {
        Imprint = "Imprint",
        OriginalProduction = "Original Production",
        BootlegProduction = "Bootleg Production",
        ReissueProduction = "Reissue Production",
        Production = "Production",
        Distributor = "Distributor",
        Holding = "Holding",
        RightsSociety = "Rights Society",
        Publisher = "Publisher",
        Manufacturer = "Manufacturer",
    }
}

vocabulary! {
    /// Direction of a relationship, from the entity that holds it.
    pub enum Direction {
        Forward = "forward",
        Backward = "backward",
    }
}

vocabulary! {
    /// Type of a work.
    pub enum WorkType {
        Song = "Song",
        Aria = "Aria",
        Ballet = "Ballet",
        Cantata = "Cantata",
        Concerto = "Concerto",
        Opera = "Opera",
        Sonata = "Sonata",
        Symphony = "Symphony",
        Soundtrack = "Soundtrack",
        Poem = "Poem",
    }
}

vocabulary! {
    /// Type of a place.
    pub enum PlaceType {
        Studio = "Studio",
        Venue = "Venue",
        StadiumArena = "Stadium",
        IndoorArena = "Indoor arena",
        ReligiousBuilding = "Religious building",
        EducationalInstitution = "Educational institution",
        PressingPlant = "Pressing plant",
        Other = "Other",
    }
}

vocabulary! {
    /// Type of an event.
    pub enum EventType {
        Concert = "Concert",
        Festival = "Festival",
        LaunchEvent = "Launch event",
        ConventionExpo = "Convention/Expo",
        MasterclassClinic = "Masterclass/Clinic",
        AwardCeremony = "Award ceremony",
        StagePerformance = "Stage performance",
    }
}

vocabulary! {
    /// Type of a series.
    pub enum SeriesType {
        ReleaseGroupSeries = "Release group series",
        ReleaseSeries = "Release series",
        RecordingSeries = "Recording series",
        WorkSeries = "Work series",
        Catalogue = "Catalogue",
        ArtistSeries = "Artist series",
        EventSeries = "Event series",
        Tour = "Tour",
        Festival = "Festival",
        Run = "Run",
        Residency = "Residency",
        Podcast = "Podcast",
        ArtistAward = "Artist award",
        RecordingAward = "Recording award",
        ReleaseAward = "Release award",
        ReleaseGroupAward = "Release group award",
        WorkAward = "Work award",
        EventAward = "Event award",
        AwardCeremony = "Award ceremony",
    }
}

vocabulary! {
    /// Type of an instrument.
    pub enum InstrumentType {
        Wind = "Wind instrument",
        String = "String instrument",
        Percussion = "Percussion instrument",
        Electronic = "Electronic instrument",
        Family = "Family",
        Ensemble = "Ensemble",
        Other = "Other instrument",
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
        // Search results send some values in lowercase.
        let f: Gender = serde_json::from_str("\"female\"").unwrap();
        assert_eq!(f, Gender::Female);
        assert_eq!(serde_json::to_string(&f).unwrap(), "\"Female\"");
        let k: Gender = serde_json::from_str("\"Non-binary\"").unwrap();
        assert_eq!(k, Gender::NonBinary);
        assert_eq!(k.to_string(), "Non-binary");
    }
}

vocabulary! {
    /// Kind of entity a collection holds (`entity-type`).
    pub enum CollectionEntityType {
        Area = "area",
        Artist = "artist",
        Event = "event",
        Genre = "genre",
        Instrument = "instrument",
        Label = "label",
        Place = "place",
        Recording = "recording",
        Release = "release",
        ReleaseGroup = "release_group",
        Series = "series",
        Work = "work",
    }
}

vocabulary! {
    /// Type of a collection (`type`).
    pub enum CollectionType {
        AreaCollection = "Area collection",
        ArtistCollection = "Artist collection",
        EventCollection = "Event collection",
        Attending = "Attending",
        MaybeAttending = "Maybe attending",
        GenreCollection = "Genre collection",
        InstrumentCollection = "Instrument collection",
        LabelCollection = "Label collection",
        PlaceCollection = "Place collection",
        RecordingCollection = "Recording collection",
        ReleaseCollection = "Release collection",
        OwnedMusic = "Owned music",
        Wishlist = "Wishlist",
        ReleaseGroupCollection = "Release group collection",
        SeriesCollection = "Series collection",
        WorkCollection = "Work collection",
    }
}
