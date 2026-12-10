//! The trust modes (HM-52 scope: "deny (default), declared (complete
//! declared inputs/outputs, sandboxed, cached), trusted (allowlisted by
//! script digest)").

use crate::error::{TrustError, TrustResult};

/// The trust mode one script record is decided under (HM-52 A1: scripts
/// are denied by default). The mode comes from the `scripts.mode` config
/// key (`hbr-model`'s schema default is `"deny"`); unknown values fail
/// closed with `HBR-2807` and must be treated as [`TrustMode::Deny`] until
/// the value is fixed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TrustMode {
    /// The fail-closed default: no script phase or build rule executes.
    /// The refusal names the record and the `scripts.mode` setting
    /// (HM-52 A1).
    #[default]
    Deny,
    /// The record executes sandboxed with exactly its declared inputs and
    /// outputs (the generated profile, ADR-0021), and its action is keyed
    /// by its declared inputs and replayed from CAS (HM-52 A2).
    Declared,
    /// The record executes as-is when its script digest is allowlisted in
    /// the [`crate::TrustStore`]; an unlisted digest stays denied
    /// (HM-52 A4).
    Trusted,
}

impl TrustMode {
    /// Parses the `scripts.mode` config value.
    ///
    /// # Errors
    ///
    /// [`TrustError::TrustModeInvalid`] (`HBR-2807`) for any value outside
    /// `deny|declared|trusted`.
    pub fn parse(value: &str) -> TrustResult<Self> {
        match value {
            "deny" => Ok(TrustMode::Deny),
            "declared" => Ok(TrustMode::Declared),
            "trusted" => Ok(TrustMode::Trusted),
            other => Err(TrustError::TrustModeInvalid {
                value: other.to_owned(),
            }),
        }
    }

    /// The canonical lowercase name (the `scripts.mode` value).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            TrustMode::Deny => "deny",
            TrustMode::Declared => "declared",
            TrustMode::Trusted => "trusted",
        }
    }
}

impl std::fmt::Display for TrustMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_three_documented_modes() {
        assert_eq!(TrustMode::parse("deny"), Ok(TrustMode::Deny));
        assert_eq!(TrustMode::parse("declared"), Ok(TrustMode::Declared));
        assert_eq!(TrustMode::parse("trusted"), Ok(TrustMode::Trusted));
        assert_eq!(TrustMode::default(), TrustMode::Deny);
    }

    #[test]
    fn unknown_value_fails_closed_with_the_registered_code() {
        let error = TrustMode::parse("permissive").expect_err("unknown mode refuses");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-2807");
        assert_eq!(
            error.diagnostic().remediation(),
            "set scripts.mode to deny, declared or trusted in hobereau.toml"
        );
    }
}
