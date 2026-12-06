//! The append-only diagnostic registry (docs/ARCHITECTURE.md §8).

use std::str::FromStr;
use std::sync::LazyLock;

use serde::Deserialize;

use crate::code::Code;
use crate::error::DiagError;

/// The registry file schema version. Bump only when the registry layout
/// itself changes in a breaking way; codes are append-only across versions.
const SUPPORTED_SCHEMA: u32 = 1;

/// The validated diagnostic registry. Entries are strictly ascending by code
/// (append-only order), unique, and each code sits inside its owner crate's
/// range (§8: 00xx diag/fs, 01xx cas, 02xx graph, 03xx toolchain/fixtures,
/// 04xx model/pbxproj, 05xx swiftpm, 06xx compile, 07xx link, 08xx
/// bundle/sign, 09xx cli).
#[derive(Debug)]
pub struct Registry {
    entries: Vec<RegistryEntry>,
}

/// One registry row: a code, its owning crate, and the message/remediation
/// templates documented for it.
#[derive(Debug)]
pub struct RegistryEntry {
    code: Code,
    crate_name: String,
    message: String,
    remediation: String,
}

impl Registry {
    /// Loads and validates a registry from its TOML text.
    ///
    /// Validation enforces the §8 contract: canonical `HBR-XXXX` codes,
    /// strictly ascending unique order (append-only), the declared schema
    /// version, non-empty templates, and codes inside the owner crate's
    /// range.
    ///
    /// # Errors
    ///
    /// Returns [`DiagError::Registry`] (`HBR-0001`) with a detail context
    /// describing the first violated rule.
    pub fn load(text: &str) -> Result<Registry, DiagError> {
        let file: RegistryFile = toml::from_str(text)
            .map_err(|e| DiagError::Registry(format!("TOML parse failed: {e}")))?;
        if file.schema != SUPPORTED_SCHEMA {
            return Err(DiagError::Registry(format!(
                "unsupported schema {} (expected {SUPPORTED_SCHEMA})",
                file.schema
            )));
        }

        let mut entries = Vec::with_capacity(file.diag.len());
        for (index, raw) in file.diag.into_iter().enumerate() {
            entries.push(RegistryEntry::from_toml(raw, index)?);
        }

        let registry = Registry { entries };
        registry.validate()?;
        Ok(registry)
    }

    /// The validated entries, strictly ascending by code.
    #[must_use]
    pub fn entries(&self) -> &[RegistryEntry] {
        &self.entries
    }

    /// The §8 range (hundreds digit) that codes of `crate_name` must sit in,
    /// or `None` for an unknown crate name.
    #[must_use]
    pub fn owner_hundreds(crate_name: &str) -> Option<u16> {
        match crate_name {
            "hbr-diag" | "hbr-fs" => Some(0),
            "hbr-cas" => Some(1),
            "hbr-graph" => Some(2),
            "hbr-toolchain" | "hbr-fixtures" => Some(3),
            "hbr-model" | "hbr-pbxproj" => Some(4),
            "hbr-swiftpm" => Some(5),
            "hbr-compile" => Some(6),
            "hbr-link" => Some(7),
            "hbr-bundle" | "hbr-sign" => Some(8),
            "hbr-cli" => Some(9),
            "xtask" => Some(10),
            _ => None,
        }
    }

    fn validate(&self) -> Result<(), DiagError> {
        let mut prev: Option<Code> = None;
        for entry in &self.entries {
            let code = entry.code();
            if let Some(prev) = prev {
                if code == &prev {
                    return Err(DiagError::Registry(format!("duplicate code {code}")));
                }
                if code < &prev {
                    return Err(DiagError::Registry(format!(
                        "code {code} breaks the ascending append-only order (previous {prev})"
                    )));
                }
            }
            let Some(hundreds) = Self::owner_hundreds(&entry.crate_name) else {
                return Err(DiagError::Registry(format!(
                    "unknown owner crate {} for code {code}",
                    entry.crate_name
                )));
            };
            if code.raw() / 100 != hundreds {
                return Err(DiagError::Registry(format!(
                    "code {code} is outside the {:02}xx range of {}",
                    hundreds, entry.crate_name
                )));
            }
            prev = Some(*code);
        }
        Ok(())
    }
}

impl RegistryEntry {
    fn from_toml(raw: EntryToml, index: usize) -> Result<RegistryEntry, DiagError> {
        let code = Code::from_str(&raw.code).map_err(|e| {
            DiagError::Registry(format!("entry {index}: {}", e.diagnostic().message()))
        })?;
        for (label, value) in [("message", &raw.message), ("remediation", &raw.remediation)] {
            if value.trim().is_empty() {
                return Err(DiagError::Registry(format!(
                    "entry {index} ({code}): empty {label} template"
                )));
            }
        }
        Ok(RegistryEntry {
            code,
            crate_name: raw.crate_,
            message: raw.message,
            remediation: raw.remediation,
        })
    }

    /// The stable code of this entry.
    #[must_use]
    pub const fn code(&self) -> &Code {
        &self.code
    }

    /// The crate that owns the code and emits the diagnostic.
    #[must_use]
    pub fn crate_name(&self) -> &str {
        &self.crate_name
    }

    /// The documented message template for the code.
    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    /// The documented remediation template for the code.
    #[must_use]
    pub fn remediation(&self) -> &str {
        &self.remediation
    }
}

#[derive(Deserialize)]
struct RegistryFile {
    schema: u32,
    #[serde(rename = "diag")]
    diag: Vec<EntryToml>,
}

#[derive(Deserialize)]
struct EntryToml {
    code: String,
    #[serde(rename = "crate")]
    crate_: String,
    message: String,
    remediation: String,
}

/// The embedded append-only registry, parsed and validated once.
///
/// # Panics
///
/// Panics if the compile-time-embedded `registry.toml` fails validation.
/// That is a build-time defect of this crate, never a runtime condition.
#[must_use]
pub fn registry() -> &'static Registry {
    static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
        Registry::load(include_str!("../registry.toml"))
            .expect("embedded registry.toml must validate")
    });
    &REGISTRY
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_registry_loads() {
        let registry = registry();
        assert!(registry.entries().len() >= 2, "diag codes exist");
        assert_eq!(registry.entries()[0].code().to_string(), "HBR-0001");
        assert_eq!(registry.entries()[0].crate_name(), "hbr-diag");
    }

    #[test]
    fn owner_hundreds_matches_section_8_table() {
        assert_eq!(Registry::owner_hundreds("hbr-diag"), Some(0));
        assert_eq!(Registry::owner_hundreds("hbr-fs"), Some(0));
        assert_eq!(Registry::owner_hundreds("hbr-cas"), Some(1));
        assert_eq!(Registry::owner_hundreds("hbr-graph"), Some(2));
        assert_eq!(Registry::owner_hundreds("hbr-toolchain"), Some(3));
        assert_eq!(Registry::owner_hundreds("hbr-fixtures"), Some(3));
        assert_eq!(Registry::owner_hundreds("hbr-model"), Some(4));
        assert_eq!(Registry::owner_hundreds("hbr-pbxproj"), Some(4));
        assert_eq!(Registry::owner_hundreds("hbr-swiftpm"), Some(5));
        assert_eq!(Registry::owner_hundreds("hbr-compile"), Some(6));
        assert_eq!(Registry::owner_hundreds("hbr-link"), Some(7));
        assert_eq!(Registry::owner_hundreds("hbr-bundle"), Some(8));
        assert_eq!(Registry::owner_hundreds("hbr-sign"), Some(8));
        assert_eq!(Registry::owner_hundreds("hbr-cli"), Some(9));
        assert_eq!(Registry::owner_hundreds("xtask"), Some(10));
        assert_eq!(Registry::owner_hundreds("hbr-nope"), None);
    }

    #[test]
    fn unknown_schema_is_rejected() {
        let text = embedded().replace("schema = 1", "schema = 99");
        let error = Registry::load(&text).expect_err("schema mismatch must fail");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0001");
    }

    fn embedded() -> String {
        std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/registry.toml"))
            .expect("registry.toml is embedded next to the manifest")
    }
}
