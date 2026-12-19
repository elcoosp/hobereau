//! The cross-host identity gate (HM-102 slice c, A1): the
//! pre-signature digest — the BLAKE3-256 hex over the Mach-O with its
//! embedded signature stripped, through the real
//! [`hbr_sign::strip_signature`] seam — and the comparison the T4 lane
//! runs between the Linux ship's digest and the macOS host's reference.
//! The digest is over the unsealed image, so two hosts that built the
//! same program compare equal however each of them sealed.
//!
//! Plan pin, quoted verbatim from `milestones/HM-102.md`:
//!
//! > **A1** "For the fixture app the pre-signature binary digest from a
//! > Linux host equals the macOS host's (T4 comparison job)."

use std::path::Path;

use hbr_fs::Digest;
use hbr_sign::strip_signature;

use crate::error::{DistError, DistResult};

/// The pre-signature digest of an executable image: BLAKE3-256 hex over
/// the image with its `LC_CODE_SIGNATURE` stripped. Bytes that are not
/// a Mach-O (or carry no signature region) digest as they are.
///
/// # Errors
///
/// [`DistError::IdentitySourceUnreadable`] when the Mach-O header or a
/// load command does not parse (`HBR-1529`).
pub fn pre_signature_digest(executable: &[u8]) -> DistResult<String> {
    let unsealed =
        strip_signature(executable).map_err(|error| DistError::IdentitySourceUnreadable {
            detail: error.to_string(),
        })?;
    Ok(Digest::of_bytes(&unsealed).to_hex())
}

/// [`pre_signature_digest`] over the executable file at `path`.
///
/// # Errors
///
/// [`DistError::IdentitySourceUnreadable`] when the file does not read
/// or the image does not parse (`HBR-1529`).
pub fn pre_signature_digest_of_file(path: &Path) -> DistResult<String> {
    let bytes = std::fs::read(path).map_err(|error| DistError::IdentitySourceUnreadable {
        detail: format!("{}: {error}", path.display()),
    })?;
    pre_signature_digest(&bytes)
}

/// What the cross-host comparison found: the two digests beside the
/// verdict.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdentityComparison {
    /// The Linux host's pre-signature digest of the executable it built.
    pub linux: String,
    /// The macOS host's reference digest of the same program.
    pub macos: String,
    /// Whether the two digests are equal.
    pub identical: bool,
}

/// Compares the Linux ship's pre-signature digest with the macOS host's
/// reference; the T4 comparison job records this value.
#[must_use]
pub fn compare_identity(linux: &str, macos: &str) -> IdentityComparison {
    IdentityComparison {
        linux: linux.to_owned(),
        macos: macos.to_owned(),
        identical: linux == macos,
    }
}

/// The identity gate: the comparison when the digests are equal, the
/// typed `HBR-1530` refusal (both digests in the message) when they
/// differ — the Linux artifact is then not the macOS host's build.
///
/// # Errors
///
/// [`DistError::ShipIdentityMismatch`] when the digests differ.
pub fn require_identity(linux: &str, macos: &str) -> DistResult<IdentityComparison> {
    let comparison = compare_identity(linux, macos);
    if comparison.identical {
        Ok(comparison)
    } else {
        Err(DistError::ShipIdentityMismatch {
            linux: linux.to_owned(),
            macos: macos.to_owned(),
        })
    }
}
