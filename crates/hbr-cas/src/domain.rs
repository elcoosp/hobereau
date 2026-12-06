//! The key domain separator (docs/ARCHITECTURE.md §5.2).

use std::fmt;
use std::str::FromStr;

use crate::error::CasError;

/// The `hbr:v1:<domain>:<blake3-hex>` domain separator set (§5.2):
/// `scan | module | swiftc | clang | link | bundle | resource | sign`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Domain {
    /// Explicit-module scan-dependency graphs
    /// (`swift-frontend -frontend -scan-dependencies`).
    Scan,
    /// Per-file explicit module maps.
    Module,
    /// `swiftc` compile products.
    Swiftc,
    /// `clang` compile products.
    Clang,
    /// Link products (executables, dylibs, bundles, `-r` objects).
    Link,
    /// Assembled `.app` bundles.
    Bundle,
    /// Copied resources.
    Resource,
    /// Signature blobs (phase 2, HM-13+).
    Sign,
}

impl Domain {
    /// Every domain, in §5.2 order. The set is closed; new domains are a
    /// §5.2 contract change.
    #[must_use]
    pub const fn all() -> [Domain; 8] {
        [
            Domain::Scan,
            Domain::Module,
            Domain::Swiftc,
            Domain::Clang,
            Domain::Link,
            Domain::Bundle,
            Domain::Resource,
            Domain::Sign,
        ]
    }

    /// The canonical lowercase name used in keys and registry templates.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Domain::Scan => "scan",
            Domain::Module => "module",
            Domain::Swiftc => "swiftc",
            Domain::Clang => "clang",
            Domain::Link => "link",
            Domain::Bundle => "bundle",
            Domain::Resource => "resource",
            Domain::Sign => "sign",
        }
    }
}

impl fmt::Display for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Domain {
    type Err = CasError;

    /// Parses one of the eight canonical lowercase domain names.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) for any name outside the §5.2
    /// domain set.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        for domain in Domain::all() {
            if domain.as_str() == s {
                return Ok(domain);
            }
        }
        Err(CasError::InvalidKey {
            detail: format!(
                "unknown domain {s:?}; expected one of scan|module|swiftc|clang|link|bundle|resource|sign"
            ),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_names_are_distinct_and_lowercase() {
        let names: Vec<&str> = Domain::all().iter().map(|d| d.as_str()).collect();
        assert_eq!(
            names.len(),
            names
                .iter()
                .collect::<std::collections::BTreeSet<_>>()
                .len(),
            "names are distinct"
        );
        for name in &names {
            assert!(
                name.bytes().all(|b| b.is_ascii_lowercase()),
                "canonical names are lowercase: {name}"
            );
        }
        assert_eq!(
            names,
            vec![
                "scan", "module", "swiftc", "clang", "link", "bundle", "resource", "sign",
            ],
            "§5.2 lists exactly these domains in this order"
        );
    }

    #[test]
    fn unknown_domain_is_hbr_0101() {
        let error = "nope".parse::<Domain>().expect_err("unknown domain");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0101");
    }
}
