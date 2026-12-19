//! The unified manifest load (milestones/HM-21.md A1/A2): the declarative
//! subset parses with zero subprocess calls; anything outside the subset
//! falls back to `swift package dump-package` through the
//! [`hbr_exec::ToolDriver`] seam, and the dumped result is memoized by
//! (manifest digest, toolchain fingerprint) so a second load performs zero
//! subprocess calls (A2). The outcome is flagged as
//! [`ManifestSource::Declarative`] or [`ManifestSource::DumpFallback`] so
//! callers can journal the fallback (the plan's "fallback is flagged").

use std::collections::BTreeMap;
use std::path::Path;

use hbr_exec::ToolDriver;

use crate::dump::DumpCache;
use crate::error::SwiftpmResult;
use crate::manifest::{PackageManifest, UnsupportedReason, parse_manifest};

/// Where a loaded manifest came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ManifestSource {
    /// The declarative subset parsed the text in-process (zero subprocess
    /// calls, HM-21 A1).
    Declarative,
    /// The manifest is outside the subset; the `dump-package` fallback
    /// produced it. Carries the [`UnsupportedReason`] that triggered the
    /// fallback (construct + span, HM-21 A3).
    DumpFallback {
        /// Why the declarative parser deferred to the tool.
        reason: UnsupportedReason,
    },
}

/// A loaded package manifest plus where it came from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedManifest {
    /// The manifest (parsed or dumped).
    pub manifest: PackageManifest,
    /// The provenance flag (A1: the fallback is observable).
    pub source: ManifestSource,
}

/// Loads a package manifest: the declarative subset first (zero
/// subprocess calls), the `dump-package` fallback through `driver`
/// otherwise, memoized in `cache` by (manifest digest,
/// `toolchain_fingerprint`) — HM-21 A1 + A2. The fingerprint comes from
/// `hbr-toolchain` (HM-16 `fingerprint()`).
///
/// # Errors
///
/// [`crate::error::SwiftpmError::DumpFailed`] (`HBR-0504`) /
/// [`crate::error::SwiftpmError::DumpOutputInvalid`] (`HBR-0505`) when the
/// fallback
/// runs and fails. The declarative path cannot fail I/O-wise: it is a
/// pure function over the text.
pub fn load_manifest(
    driver: &impl ToolDriver,
    package_root: &Path,
    raw_env: &BTreeMap<String, String>,
    manifest_text: &str,
    toolchain_fingerprint: &str,
    cache: &mut DumpCache,
) -> SwiftpmResult<LoadedManifest> {
    match parse_manifest(manifest_text) {
        Ok(manifest) => Ok(LoadedManifest {
            manifest,
            source: ManifestSource::Declarative,
        }),
        Err(reason) => {
            let manifest = cache.dump(
                driver,
                package_root,
                raw_env,
                manifest_text,
                toolchain_fingerprint,
            )?;
            Ok(LoadedManifest {
                manifest,
                source: ManifestSource::DumpFallback { reason },
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sources_are_flagged_with_their_reason() {
        let declarative = ManifestSource::Declarative;
        let fallback = ManifestSource::DumpFallback {
            reason: UnsupportedReason {
                construct: "`#if` compiler directive".to_owned(),
                detail: "detail".to_owned(),
                span: hbr_diag::Span::new("Package.swift", 2, 1, 2, 4),
            },
        };
        assert_eq!(declarative, ManifestSource::Declarative);
        assert_ne!(declarative, fallback);
    }
}
