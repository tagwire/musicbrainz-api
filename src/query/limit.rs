//! Page size (ADR-017).

use std::fmt;

/// Page size, always within `1..=100`.
///
/// ```
/// use musicbrainz_api::query::Limit;
///
/// let ten = Limit::of::<10>(); // checked at compile time
/// assert_eq!(ten.get(), 10);
/// assert!(Limit::new(0).is_none());
/// ```
///
/// Out-of-range constants do not compile:
///
/// ```compile_fail
/// let _ = musicbrainz_api::query::Limit::of::<101>();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Limit(u8);

impl Limit {
    /// 1.
    pub const MIN: Self = Self(1);
    /// 25, the API default.
    pub const DEFAULT: Self = Self(25);
    /// 100, the API maximum.
    pub const MAX: Self = Self(100);

    /// Checked at run time.
    #[must_use]
    pub const fn new(n: u8) -> Option<Self> {
        if n >= 1 && n <= 100 {
            Some(Self(n))
        } else {
            None
        }
    }

    /// Checked at compile time.
    #[must_use]
    pub const fn of<const N: u8>() -> Self {
        const { assert!(N >= 1 && N <= 100, "Limit must be within 1..=100") };
        Self(N)
    }

    /// The value.
    #[must_use]
    pub const fn get(self) -> u8 {
        self.0
    }
}

impl Default for Limit {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// A page size outside `1..=100`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("limit {0} is outside 1..=100")]
pub struct InvalidLimit(u8);

impl InvalidLimit {
    /// The refused value.
    #[must_use]
    pub const fn value(&self) -> u8 {
        self.0
    }
}

impl TryFrom<u8> for Limit {
    type Error = InvalidLimit;

    fn try_from(n: u8) -> Result<Self, InvalidLimit> {
        Self::new(n).ok_or(InvalidLimit(n))
    }
}

impl fmt::Display for Limit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds() {
        assert_eq!(Limit::new(1), Some(Limit::MIN));
        assert_eq!(Limit::new(100), Some(Limit::MAX));
        assert_eq!(Limit::try_from(101), Err(InvalidLimit(101)));
        assert_eq!(Limit::try_from(0).map_err(|e| e.value()), Err(0));
        assert_eq!(Limit::of::<25>(), Limit::default());
    }
}
