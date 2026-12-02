//! Disc identification: MusicBrainz disc ID and CD table of contents.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::InvalidId;

/// MusicBrainz disc ID: 28 characters of `[A-Za-z0-9._-]`, computed from a
/// CD's table of contents, e.g. `2y0jFMwYQP7gb9iSUKagmoT6DIw-`.
///
/// ```
/// use musicbrainz_api::ids::DiscId;
///
/// let id: DiscId = "2y0jFMwYQP7gb9iSUKagmoT6DIw-".parse()?;
/// assert_eq!(id.as_str(), "2y0jFMwYQP7gb9iSUKagmoT6DIw-");
/// assert!("too-short".parse::<DiscId>().is_err());
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DiscId([u8; 28]);

impl DiscId {
    /// The disc ID.
    #[must_use]
    pub fn as_str(&self) -> &str {
        // Only ASCII is ever stored.
        std::str::from_utf8(&self.0).unwrap_or_default()
    }
}

impl FromStr for DiscId {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let s = s.trim();
        let ok = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-');
        let bytes: [u8; 28] = s
            .as_bytes()
            .try_into()
            .ok()
            .filter(|b: &[u8; 28]| b.iter().all(ok))
            .ok_or_else(|| InvalidId::new("disc id", format!("`{s}` is not a disc ID")))?;
        Ok(Self(bytes))
    }
}

impl fmt::Display for DiscId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for DiscId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "DiscId({})", self.as_str())
    }
}

impl Serialize for DiscId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for DiscId {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = <std::borrow::Cow<'de, str>>::deserialize(d)?;
        s.parse().map_err(serde::de::Error::custom)
    }
}

/// Table of contents of an audio CD: first and last track numbers, the
/// lead-out offset and one start offset per track, in sectors.
///
/// Parsed from the usual `first last lead-out offset…` form, separated by
/// spaces or `+`; checked for consistency (1 to 99 tracks, increasing
/// offsets, all before the lead-out).
///
/// ```
/// use musicbrainz_api::ids::Toc;
///
/// let toc: Toc = "1+3+40000+150+12000+25000".parse()?;
/// assert_eq!((toc.first_track(), toc.last_track(), toc.lead_out()), (1, 3, 40000));
/// assert_eq!(toc.to_string(), "1 3 40000 150 12000 25000");
/// assert!("1 3 40000 150 25000 12000".parse::<Toc>().is_err());
/// # Ok::<(), musicbrainz_api::ids::InvalidId>(())
/// ```
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Toc {
    first_track: u8,
    lead_out: u32,
    offsets: Vec<u32>,
}

impl Toc {
    /// A table of contents from its parts.
    ///
    /// # Errors
    ///
    /// [`InvalidId`] when the parts are inconsistent.
    pub fn new(first_track: u8, lead_out: u32, offsets: Vec<u32>) -> Result<Self, InvalidId> {
        let invalid = |reason: &str| Err(InvalidId::new("toc", reason.to_owned()));
        if first_track == 0 {
            return invalid("the first track number starts at 1");
        }
        let last = usize::from(first_track)
            .saturating_add(offsets.len())
            .saturating_sub(1);
        if offsets.is_empty() || last > 99 {
            return invalid("1 to 99 tracks, numbered up to 99");
        }
        if !offsets.windows(2).all(|w| matches!(w, [a, b] if a < b)) {
            return invalid("track offsets must increase");
        }
        if offsets.last().is_some_and(|&o| o >= lead_out) {
            return invalid("the lead-out comes after every track");
        }
        Ok(Self {
            first_track,
            lead_out,
            offsets,
        })
    }

    /// Number of the first track.
    #[must_use]
    pub const fn first_track(&self) -> u8 {
        self.first_track
    }

    /// Number of the last track.
    #[must_use]
    pub fn last_track(&self) -> u8 {
        let count = u8::try_from(self.offsets.len()).unwrap_or(u8::MAX);
        self.first_track.saturating_add(count).saturating_sub(1)
    }

    /// Offset of the lead-out, in sectors.
    #[must_use]
    pub const fn lead_out(&self) -> u32 {
        self.lead_out
    }

    /// Start offset of each track, in sectors.
    #[must_use]
    pub fn offsets(&self) -> &[u32] {
        &self.offsets
    }
}

impl FromStr for Toc {
    type Err = InvalidId;

    fn from_str(s: &str) -> Result<Self, InvalidId> {
        let invalid = || InvalidId::new("toc", format!("`{s}` is not a table of contents"));
        let numbers = s
            .split(|c: char| c == '+' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .map(|p| p.parse::<u32>().map_err(|_| invalid()))
            .collect::<Result<Vec<_>, _>>()?;
        let [first, last, lead_out, offsets @ ..] = numbers.as_slice() else {
            return Err(invalid());
        };
        let first_track = u8::try_from(*first).map_err(|_| invalid())?;
        let count = last
            .checked_sub(*first)
            .and_then(|d| d.checked_add(1))
            .ok_or_else(invalid)?;
        if usize::try_from(count).ok() != Some(offsets.len()) {
            return Err(invalid());
        }
        Self::new(first_track, *lead_out, offsets.to_vec())
    }
}

impl fmt::Display for Toc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} {} {}",
            self.first_track,
            self.last_track(),
            self.lead_out
        )?;
        for o in &self.offsets {
            write!(f, " {o}")?;
        }
        Ok(())
    }
}

impl fmt::Debug for Toc {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Toc({self})")
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::arithmetic_side_effects, reason = "tests")]
    use super::*;

    #[test]
    fn disc_ids() {
        for ok in [
            "2y0jFMwYQP7gb9iSUKagmoT6DIw-",
            "K8GqlfopSW_Cdc4S8fVDoQj680E-",
            "a.b_c-d.e_f-g.h_i-j.k_l-m.n_",
        ] {
            assert!(ok.parse::<DiscId>().is_ok(), "{ok}");
        }
        for bad in [
            "",
            "2y0jFMwYQP7gb9iSUKagmoT6DIw",
            "2y0jFMwYQP7gb9iSUKagmoT6DIw--",
            "2y0jFMwYQP7gb9iSUKagmoT6DI/-",
            "2y0jFMwYQP7gb9iSUKagmoT6DIé-",
        ] {
            assert!(bad.parse::<DiscId>().is_err(), "{bad}");
        }
        let id: DiscId = serde_json::from_str(r#""2y0jFMwYQP7gb9iSUKagmoT6DIw-""#).unwrap();
        assert_eq!(
            serde_json::to_string(&id).unwrap(),
            r#""2y0jFMwYQP7gb9iSUKagmoT6DIw-""#
        );
    }

    #[test]
    fn tocs() {
        let toc: Toc = "1 12 267225 150 22767 41887 58317 72102 91375 104652 115380 132165 143932 159870 174597"
            .parse()
            .unwrap();
        assert_eq!(
            (toc.first_track(), toc.last_track(), toc.offsets().len()),
            (1, 12, 12)
        );
        let back: Toc = toc.to_string().parse().unwrap();
        assert_eq!(back, toc);
        // A disc starting at track 3 (enhanced CD with a data session).
        assert_eq!("3 4 9000 150 4000".parse::<Toc>().unwrap().last_track(), 4);
        for bad in [
            "",
            "1 2",
            "1 2 9000 150",
            "1 1 9000 150 4000",
            "0 1 9000 150",
            "2 1 9000 150",
            "1 2 9000 4000 150",
            "1 2 9000 150 9000",
            "1 1 x 150",
            "300 300 9000 150",
        ] {
            assert!(bad.parse::<Toc>().is_err(), "{bad}");
        }
        assert!(Toc::new(1, 9000, vec![]).is_err());
        assert!(Toc::new(99, 9000, vec![150, 300]).is_err());
    }

    proptest::proptest! {
        #[test]
        fn never_panic(s in ".*") {
            let _ = s.parse::<DiscId>();
            let _ = s.parse::<Toc>();
        }

        #[test]
        fn display_round_trips(first in 1u8..=50, mut offsets in proptest::collection::btree_set(150u32..300_000, 1..40)) {
            let offsets: Vec<u32> = std::mem::take(&mut offsets).into_iter().collect();
            let lead_out = offsets.last().copied().unwrap_or(0) + 1;
            let toc = Toc::new(first, lead_out, offsets).unwrap();
            proptest::prop_assert_eq!(toc.to_string().parse::<Toc>().unwrap(), toc);
        }
    }
}
