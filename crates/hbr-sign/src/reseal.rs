//! The re-seal operation (docs/HM-13-SIGN.md §4): read the assembled
//! bundle tree, synthesize `CodeResources`, and hand the executable to
//! the [`crate::Signer`] seam (HM-78) — deterministically, idempotently
//! and with zero tool invocations (the §5.4 `FakeDriver` proves it in
//! tests).

use std::path::Path;

use hbr_fs::{walk_sorted, write_atomic};
use sha2::{Digest, Sha256};

use crate::code_resources::{NestedCode, ResourceEntry, render as render_code_resources};
use crate::embedded::SealMechanism;
use crate::error::{SignError, SignResult};
use crate::hex;
use crate::signer::{AdhocSigner, Signer, SigningIdentity};

/// The executable-prefix exclusion of the resource walk.
const MACOS_PREFIX: &str = "Contents/MacOS/";
/// The signature-dir exclusion of the resource walk.
const SIGNATURE_DIR: &str = "Contents/_CodeSignature/";
/// The `Info.plist` path, relative to the bundle root.
const INFO_PLIST: &str = "Contents/Info.plist";
/// The flat (iOS-family) layout's `Info.plist` path, relative to the
/// bundle root.
const FLAT_INFO_PLIST: &str = "Info.plist";
/// The flat (iOS-family) layout's signature dir, relative to the bundle
/// root.
const FLAT_SIGNATURE_DIR: &str = "_CodeSignature/";

/// The bundle layout one re-seal reads: where the plist, the executable,
/// the resources and the signature live.
#[derive(Clone, Copy)]
enum Layout {
    /// The macOS-family tree: everything under `Contents/`.
    ContentsTree,
    /// The iOS-family tree (HM-67 A4): the plist, the executable and
    /// the resources sit at the bundle root.
    Flat,
}

impl Layout {
    /// The `Info.plist` path, relative to the bundle root.
    const fn info_plist(self) -> &'static str {
        match self {
            Self::ContentsTree => INFO_PLIST,
            Self::Flat => FLAT_INFO_PLIST,
        }
    }

    /// The directory the executable sits in, relative to the bundle root,
    /// with its trailing slash (empty at a flat root).
    const fn executable_dir(self) -> &'static str {
        match self {
            Self::ContentsTree => MACOS_PREFIX,
            Self::Flat => "",
        }
    }

    /// The signature dir, relative to the bundle root (trailing slash).
    const fn signature_dir(self) -> &'static str {
        match self {
            Self::ContentsTree => SIGNATURE_DIR,
            Self::Flat => FLAT_SIGNATURE_DIR,
        }
    }

    /// Whether the resource walk covers `rel` (a bundle-relative token)
    /// given the executable's bundle-relative path: the plist, the
    /// executable and the signature itself never ride `CodeResources`.
    fn covers(self, rel: &str, executable_rel: &str) -> bool {
        let excluded = match self {
            Self::ContentsTree => {
                rel == INFO_PLIST || rel.starts_with(MACOS_PREFIX) || rel.starts_with(SIGNATURE_DIR)
            }
            Self::Flat => {
                rel == FLAT_INFO_PLIST
                    || rel == executable_rel
                    || rel.starts_with(FLAT_SIGNATURE_DIR)
            }
        };
        !excluded
    }

    /// The `CodeResources`-relative spelling of a bundle-relative
    /// resource path (`Contents/Resources/…` → `Resources/…`; a flat
    /// path is already bundle-root-relative).
    fn resource_rel(self, rel: &str) -> SignResult<&str> {
        match self {
            Self::ContentsTree => {
                rel.strip_prefix("Contents/")
                    .ok_or_else(|| SignError::InputsUnreadable {
                        path: rel.to_owned(),
                        detail: "the assembled tree must live under Contents/".to_owned(),
                    })
            }
            Self::Flat => Ok(rel),
        }
    }
}

/// What one re-seal produced, for the journal and the build summary.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResealReport {
    /// The bundle identifier sealed into the `CodeDirectory`.
    pub identifier: String,
    /// The SHA-256 hex digest of the emitted `SuperBlob`.
    pub blob_sha256: String,
    /// The SHA-256 hex digest of the emitted `CodeResources` bytes.
    pub code_resources_sha256: String,
    /// The number of code-slot page hashes.
    pub code_slots: u32,
    /// The number of special-slot hashes (always 3: info, requirements,
    /// resources).
    pub special_slots: u32,
    /// How the blob was written.
    pub mechanism: SealMechanism,
}

/// Re-seals the assembled bundle at `app_dir` (docs/HM-13-SIGN.md §4):
/// extracts the identifier and executable from `Contents/Info.plist`,
/// renders a fresh `CodeResources`, and seals the executable through the
/// [`crate::Signer`] seam (`AdhocSigner`, HM-78) with the identity the
/// tree defines. Sealing an already-sealed tree is idempotent: the
/// trailing blob is stripped before hashing, so identical trees re-seal
/// to identical bytes.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] (`HBR-0807`) when the tree or its
/// `Info.plist` keys are missing, [`SignError::MissingIdentifier`]
/// (`HBR-0810`) when `CFBundleIdentifier` is absent,
/// [`SignError::MalformedSignature`] (`HBR-0808`) when an existing
/// signature cannot be parsed, [`SignError::BlobSpaceExhausted`]
/// (`HBR-0809`) when the blob exceeds the reserved space,
/// [`SignError::MachOEdit`] (`HBR-1403`) when the executable image
/// cannot take the load-command edit.
pub fn reseal(app_dir: &Path) -> SignResult<ResealReport> {
    reseal_at(app_dir, Layout::ContentsTree, &[])
}

/// Re-seals the assembled FLAT bundle at `app_dir` (the iOS-family
/// layout of HM-67 A4 — the HM-102 Linux ship path's app): extracts the
/// identifier and executable from the root `Info.plist`, renders a fresh
/// `CodeResources` over the bundle-root-relative resources, and seals
/// the executable through the [`crate::Signer`] seam (`AdhocSigner`) —
/// the same operation as [`reseal`], read from the flat layout. Sealing
/// an already-sealed tree is idempotent.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] (`HBR-0807`) when the tree or its
/// `Info.plist` keys are missing, [`SignError::MissingIdentifier`]
/// (`HBR-0810`) when `CFBundleIdentifier` is absent,
/// [`SignError::MalformedSignature`] (`HBR-0808`) when an existing
/// signature cannot be parsed, [`SignError::BlobSpaceExhausted`]
/// (`HBR-0809`) when the blob exceeds the reserved space,
/// [`SignError::MachOEdit`] (`HBR-1403`) when the executable image
/// cannot take the load-command edit.
pub fn reseal_flat(app_dir: &Path) -> SignResult<ResealReport> {
    reseal_at(app_dir, Layout::Flat, &[])
}

/// Re-seals the `Contents`-layout bundle at `app_dir` with the nested
/// code entries the deep pass already sealed: the plain resource walk
/// skips every nested component subtree and the nested components ride
/// `files2` as their `cdhash` + `requirement` pair (HM-82 A2 codesign
/// parity). `nested` paths are `Contents`-relative.
pub(crate) fn reseal_with_nested(
    app_dir: &Path,
    nested: &[NestedCode],
) -> SignResult<ResealReport> {
    reseal_at(app_dir, Layout::ContentsTree, nested)
}

/// The layout-shared re-seal core of [`reseal`] and [`reseal_flat`].
fn reseal_at(app_dir: &Path, layout: Layout, nested: &[NestedCode]) -> SignResult<ResealReport> {
    let info_rel = layout.info_plist();
    let info_plist_path = app_dir.join(info_rel);
    let info_plist =
        std::fs::read(&info_plist_path).map_err(|error| SignError::InputsUnreadable {
            path: info_rel.to_owned(),
            detail: error.to_string(),
        })?;
    let identifier =
        plist_string(&info_plist, "CFBundleIdentifier").ok_or(SignError::MissingIdentifier)?;
    let executable_name = plist_string(&info_plist, "CFBundleExecutable").ok_or_else(|| {
        SignError::InputsUnreadable {
            path: info_rel.to_owned(),
            detail: "no CFBundleExecutable key".to_owned(),
        }
    })?;
    let executable_rel = format!("{}{executable_name}", layout.executable_dir());
    let executable_path = app_dir.join(&executable_rel);
    let executable =
        std::fs::read(&executable_path).map_err(|error| SignError::InputsUnreadable {
            path: executable_rel.clone(),
            detail: error.to_string(),
        })?;

    let entries = resource_entries(app_dir, layout, &executable_rel, nested)?;
    let resources_xml = render_code_resources(&entries, nested)?;
    let identity = SigningIdentity {
        identifier: identifier.clone(),
        info_plist: info_plist.clone(),
        requirements: crate::blob::empty_requirements(),
        code_resources: Some(resources_xml.clone().into_bytes()),
        entitlements: None,
        der_entitlements: None,
        runtime: false,
    };
    let output = AdhocSigner.seal(&executable, &identity)?;

    let signature_dir = layout.signature_dir();
    let resources_rel = format!("{signature_dir}CodeResources");
    let resources_path = app_dir.join(&resources_rel);
    let resources_dir = resources_path
        .parent()
        .ok_or_else(|| SignError::InputsUnreadable {
            path: signature_dir.to_owned(),
            detail: "the CodeResources path has no parent directory".to_owned(),
        })?;
    std::fs::create_dir_all(resources_dir).map_err(|error| SignError::InputsUnreadable {
        path: signature_dir.to_owned(),
        detail: error.to_string(),
    })?;
    write_atomic(&resources_path, resources_xml.as_bytes()).map_err(|error| {
        SignError::InputsUnreadable {
            path: signature_dir.to_owned(),
            detail: error.to_string(),
        }
    })?;
    write_atomic(&executable_path, &output.sealed).map_err(|error| {
        SignError::InputsUnreadable {
            path: executable_rel,
            detail: error.to_string(),
        }
    })?;

    Ok(ResealReport {
        identifier,
        blob_sha256: output.blob_sha256,
        code_resources_sha256: hex(&Sha256::digest(resources_xml.as_bytes())),
        code_slots: output.code_slots,
        special_slots: output.special_slots,
        mechanism: output.mechanism,
    })
}

/// Re-computes the bundle-tree digest of the sealed tree (`hbr-bundle`
/// owns the digest domain; the CLI re-digests after the sign stage).
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] when the tree cannot be re-read.
pub fn sealed_tree_digest(app_dir: &Path) -> SignResult<String> {
    let tokens = walk_sorted(app_dir).map_err(|error| SignError::InputsUnreadable {
        path: app_dir.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut hasher = Sha256::new();
    for token in &tokens {
        let path = app_dir.join(token.as_path());
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| SignError::InputsUnreadable {
            path: path.display().to_string(),
            detail: error.to_string(),
        })?;
        hasher.update(token.as_str().as_bytes());
        hasher.update(b"\n");
        hasher.update(&bytes);
        hasher.update(b"\n");
    }
    Ok(hex(&hasher.finalize()))
}

/// Walks the assembled tree and hashes every file that `CodeResources`
/// covers: everything except the layout's `Info.plist`, the executable
/// and `_CodeSignature` itself.
fn resource_entries(
    app_dir: &Path,
    layout: Layout,
    executable_rel: &str,
    nested: &[NestedCode],
) -> SignResult<Vec<ResourceEntry>> {
    let tokens = walk_sorted(app_dir).map_err(|error| SignError::InputsUnreadable {
        path: app_dir.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut entries = Vec::new();
    for token in &tokens {
        let rel = token.as_str();
        if !layout.covers(rel, executable_rel) {
            continue;
        }
        let path = app_dir.join(token.as_path());
        // The sorted walk carries directory tokens too; only files hash.
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        let contents_rel = layout.resource_rel(rel)?;
        if nested.iter().any(|code| {
            contents_rel == code.rel
                || contents_rel
                    .strip_prefix(code.rel.as_str())
                    .is_some_and(|rest| rest.starts_with('/'))
        }) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|error| SignError::InputsUnreadable {
            path: rel.to_owned(),
            detail: error.to_string(),
        })?;
        entries.push(ResourceEntry {
            rel: contents_rel.to_owned(),
            sha1: crate::code_resources::sha1(&bytes),
            sha256: Sha256::digest(&bytes).into(),
        });
    }
    Ok(entries)
}

/// Extracts the `<string>` value of `key` from the canonical plist XML
/// subset `hbr-bundle` writes: `<key>NAME</key>` followed by the next
/// `<string>` element. The `Info.plist` is machine-written by the HM-11
/// synthesis; hand-authored extra XML between the two tags is not a
/// phase-2 shape and yields `None` (fail closed).
pub(crate) fn plist_string(info_plist: &[u8], key: &str) -> Option<String> {
    let text = std::str::from_utf8(info_plist).ok()?;
    let marker = format!("<key>{key}</key>");
    let key_at = text.find(&marker)?;
    let after_key = &text[key_at + marker.len()..];
    let open = after_key.find("<string>")?;
    let body = &after_key[open + "<string>".len()..];
    let close = body.find("</string>")?;
    Some(body[..close].to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plist_string_reads_the_canonical_subset() {
        let plist = b"<?xml version=\"1.0\"?>\n<plist><dict><key>CFBundleIdentifier</key>\
            <string>dev.elcoosp.hello</string><key>CFBundleExecutable</key>\
            <string>HelloApp</string></dict></plist>\n";
        assert_eq!(
            plist_string(plist, "CFBundleIdentifier").as_deref(),
            Some("dev.elcoosp.hello")
        );
        assert_eq!(
            plist_string(plist, "CFBundleExecutable").as_deref(),
            Some("HelloApp")
        );
        assert_eq!(plist_string(plist, "CFBundleVersion"), None);
        assert_eq!(plist_string(b"not xml", "CFBundleIdentifier"), None);
    }

    #[test]
    fn hex_is_lowercase_and_zero_padded() {
        assert_eq!(crate::hex(&[0x00, 0xAB]), "00ab");
    }
}
