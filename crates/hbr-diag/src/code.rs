//! The stable diagnostic code type.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::fmt;
use std::str::FromStr;

use crate::error::DiagError;

/// A stable diagnostic code, rendered as `HBR-XXXX` with exactly four digits
/// (`HBR-0001`…`HBR-9999`). Codes live in the append-only registry
/// (`crates/hbr-diag/registry.toml`) and are never reused or renumbered
/// (docs/ARCHITECTURE.md §8).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Code(u16);

impl Code {
    /// Creates a code from its raw 1–9999 value (`new(2)` is `HBR-0002`).
    /// Prefer [`FromStr`] when building codes from text.
    ///
    /// # Panics
    ///
    /// Panics when `raw` is outside `1..=9999`; codes start at `HBR-0001`
    /// and carry exactly four digits. With literal arguments this is a
    /// compile-time-checkable invariant.
    #[must_use]
    pub const fn new(raw: u16) -> Self {
        assert!(raw >= 1 && raw <= 9999, "codes are HBR-0001..HBR-9999");
        Code(raw)
    }

    /// The raw numeric value (`2` for `HBR-0002`).
    #[must_use]
    pub const fn raw(self) -> u16 {
        self.0
    }
}

impl fmt::Display for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HBR-{:04}", self.0)
    }
}

impl fmt::Debug for Code {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Code({self})")
    }
}

/// Serializes as the canonical `HBR-XXXX` text so JSON round-trips keep
/// their golden-stable string shape (HM-06 A4).
impl Serialize for Code {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// Deserializes from the canonical `HBR-XXXX` text via [`FromStr`].
impl<'de> Deserialize<'de> for Code {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        Code::from_str(&text)
            .map_err(|error| serde::de::Error::custom(error.diagnostic().message()))
    }
}

impl FromStr for Code {
    type Err = DiagError;

    /// Parses a canonical `HBR-XXXX` code with exactly four ASCII digits.
    ///
    /// # Errors
    ///
    /// Returns [`DiagError::Code`] (`HBR-0002`) when the string does not
    /// match `HBR-` followed by four digits.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let Some(digits) = s.strip_prefix("HBR-") else {
            return Err(DiagError::Code(format!("missing HBR- prefix: {s}")));
        };
        if digits.len() != 4 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return Err(DiagError::Code(format!(
                "expected exactly four digits after HBR-: {s}"
            )));
        }
        let raw = digits
            .parse::<u16>()
            .map_err(|_| DiagError::Code(format!("code out of range: {s}")))?;
        if raw == 0 {
            return Err(DiagError::Code(format!("codes start at HBR-0001: {s}")));
        }
        Ok(Code(raw))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_pads_to_four_digits() {
        assert_eq!(Code::new(2).to_string(), "HBR-0002");
        assert_eq!(Code::new(9999).to_string(), "HBR-9999");
    }

    #[test]
    fn parse_accepts_canonical_form_and_rejects_the_rest() {
        assert_eq!(Code::from_str("HBR-0002").unwrap(), Code::new(2));
        for bad in [
            "hbr-0002",
            "HBR-2",
            "HBR-00022",
            "HBR-abcd",
            "HBR-",
            "",
            "HBR-0000",
        ] {
            assert!(
                Code::from_str(bad).is_err(),
                "{bad:?} must not parse as a code"
            );
        }
    }
}
