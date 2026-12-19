//! The key domain separator (docs/ARCHITECTURE.md A.6, HM-09 scope).

use std::fmt;
use std::str::FromStr;

use crate::error::CasError;

/// The `hbr:v1:<domain>:<blake3-hex>` domain separator set (A.6; the
/// closed list of HM-09's scope line): `scan | module | swiftc | clang |
/// link | bundle | resource | sign | archive | dsym | script | plugin`.
/// HM-114 appends `doc` (`DocC` documentation products) per the
/// append-at-the-end contract change this type's docs sanction. HM-115
/// appends `lint` (lint and format products) the same way.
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
    /// Signature blobs.
    Sign,
    /// Final archives (`xcarchive`).
    Archive,
    /// dSYM debug-information products.
    Dsym,
    /// Script-phase products (deny-by-default until the trust model).
    Script,
    /// Plugin products (build-tool and command plugins).
    Plugin,
    /// Documentation products (symbol graphs, `docc convert` outputs;
    /// HM-114).
    Doc,
    /// Lint and format products (per-file lint reports and fmt
    /// outcomes, keyed by tool, config and file digests; HM-115).
    Lint,
}

impl Domain {
    /// Every domain, in HM-09 scope order (HM-114 appends `doc` and
    /// HM-115 appends `lint` at the end). The set is closed; new domains
    /// are a contract change that appends to the end.
    #[must_use]
    pub const fn all() -> [Domain; 14] {
        [
            Domain::Scan,
            Domain::Module,
            Domain::Swiftc,
            Domain::Clang,
            Domain::Link,
            Domain::Bundle,
            Domain::Resource,
            Domain::Sign,
            Domain::Archive,
            Domain::Dsym,
            Domain::Script,
            Domain::Plugin,
            Domain::Doc,
            Domain::Lint,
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
            Domain::Archive => "archive",
            Domain::Dsym => "dsym",
            Domain::Script => "script",
            Domain::Plugin => "plugin",
            Domain::Doc => "doc",
            Domain::Lint => "lint",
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

    /// Parses one of the canonical lowercase domain names.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) for any name outside the A.6
    /// domain set.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        for domain in Domain::all() {
            if domain.as_str() == s {
                return Ok(domain);
            }
        }
        Err(CasError::InvalidKey {
            detail: format!(
                "unknown domain {s:?}; expected one of scan|module|swiftc|clang|link|bundle|resource|sign|archive|dsym|script|plugin|doc|lint"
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
                "archive", "dsym", "script", "plugin", "doc", "lint",
            ],
            "A.6 / HM-09 scope lists these domains in this order (HM-114 appends doc, HM-115 appends lint)"
        );
    }

    #[test]
    fn unknown_domain_is_hbr_0101() {
        let error = "nope".parse::<Domain>().expect_err("unknown domain");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0101");
    }
}
