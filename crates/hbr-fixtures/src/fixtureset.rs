//! The linker probe fixture bundle (docs/ARCHITECTURE.md §5.5, HM-10): the
//! deterministic artifacts a linker `probe` links and parses.

use crate::error::FixturesResult;
use crate::macho::{macho_object, thin_archive};

/// The artifacts a [`crate::Linker`](crate) probe needs: a tiny Mach-O
/// object to link, a thin archive for archive inputs and a tbd stub text
/// for dylib references. Every field is a pure function of fixed inputs,
/// so two runs build byte-identical sets (HM-05 A1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FixtureSet {
    /// The object file the probe links (real Mach-O: header + one
    /// `__TEXT,__text` section, parseable with the `object` crate).
    pub object: Vec<u8>,
    /// A thin `ar` archive wrapping one object member.
    pub archive: Vec<u8>,
    /// A tbd v3 stub text for a dylib reference (`-lSystem` shape).
    pub tbd: String,
}

impl FixtureSet {
    /// Builds the deterministic fixture set.
    ///
    /// # Errors
    ///
    /// [`crate::FixturesError::InvalidInput`] when a fixture payload
    /// exceeds the 32-bit fixture layout (never for these fixed inputs).
    pub fn build() -> FixturesResult<Self> {
        let member = macho_object(b"hobereau probe archive member")?;
        Ok(FixtureSet {
            object: macho_object(b"hobereau probe object")?,
            archive: thin_archive(&[("probe.o".to_owned(), member)])?,
            tbd: tbd_stub().to_owned(),
        })
    }
}

/// The fixed tbd stub: one re-exported system symbol, no paths.
const fn tbd_stub() -> &'static str {
    "--- !tapi-tbd-v3\narchs:           [ arm64 ]\nplatform:        macosx\ninstall-name:    /usr/lib/libSystem.dylib\ncurrent-version: 0.0.0\nexports:\n  - archs:           [ arm64 ]\n    symbols:         [ _hobereau_probe ]\n...\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_runs_are_byte_identical() {
        let first = FixtureSet::build().expect("fixtures build");
        let second = FixtureSet::build().expect("fixtures build");
        assert_eq!(first, second, "HM-05 A1: builders are deterministic");
        // MH_MAGIC_64 = 0xFEED_FACF, little-endian.
        assert_eq!(&first.object[0..4], &[0xCF, 0xFA, 0xED, 0xFE]);
        assert!(first.archive.starts_with(b"!<arch>\n"));
        assert!(first.tbd.contains("tapi-tbd-v3"));
        assert!(first.tbd.contains("libSystem.dylib"));
    }
}
