//! The re-seal operation (docs/HM-13-SIGN.md §4): read the assembled
//! bundle tree, synthesize `CodeResources`, rebuild the `CodeDirectory`
//! and write the sealed executable — deterministically, idempotently and
//! with zero tool invocations (the §5.4 `FakeDriver` proves it in tests).

use std::path::Path;

use hbr_fs::{walk_sorted, write_atomic};
use sha2::{Digest, Sha256};

use crate::code_directory::{CodeDirectory, SpecialSlot, page_hashes, special_hash};
use crate::code_resources::{ResourceEntry, render as render_code_resources};
use crate::embedded::{self, SealMechanism};
use crate::error::{SignError, SignResult};

/// The executable-prefix exclusion of the resource walk.
const MACOS_PREFIX: &str = "Contents/MacOS/";
/// The signature-dir exclusion of the resource walk.
const SIGNATURE_DIR: &str = "Contents/_CodeSignature/";
/// The `Info.plist` path, relative to the bundle root.
const INFO_PLIST: &str = "Contents/Info.plist";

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
/// resolves the code region of `Contents/MacOS/<executable>`, writes a
/// fresh `CodeResources` and rebuilds the embedded `SuperBlob`. Sealing an
/// already-sealed tree is idempotent: the trailing blob is stripped
/// before hashing, so identical trees re-seal to identical bytes.
///
/// # Errors
///
/// [`SignError::InputsUnreadable`] (`HBR-0807`) when the tree or its
/// `Info.plist` keys are missing, [`SignError::MissingIdentifier`]
/// (`HBR-0810`) when `CFBundleIdentifier` is absent,
/// [`SignError::MalformedSignature`] (`HBR-0808`) when an existing
/// signature cannot be parsed, [`SignError::BlobSpaceExhausted`]
/// (`HBR-0809`) when the blob exceeds the reserved space.
pub fn reseal(app_dir: &Path) -> SignResult<ResealReport> {
    let info_plist_path = app_dir.join(INFO_PLIST);
    let info_plist =
        std::fs::read(&info_plist_path).map_err(|error| SignError::InputsUnreadable {
            path: INFO_PLIST.to_owned(),
            detail: error.to_string(),
        })?;
    let identifier =
        plist_string(&info_plist, "CFBundleIdentifier").ok_or(SignError::MissingIdentifier)?;
    let executable_name = plist_string(&info_plist, "CFBundleExecutable").ok_or_else(|| {
        SignError::InputsUnreadable {
            path: INFO_PLIST.to_owned(),
            detail: "no CFBundleExecutable key".to_owned(),
        }
    })?;
    let executable_path = app_dir
        .join("Contents")
        .join("MacOS")
        .join(&executable_name);
    let executable =
        std::fs::read(&executable_path).map_err(|error| SignError::InputsUnreadable {
            path: format!("Contents/MacOS/{executable_name}"),
            detail: error.to_string(),
        })?;

    let region = embedded::resolve(&executable)?;
    let entries = resource_entries(app_dir)?;
    let info_hash = special_hash(&info_plist);
    let resources_xml = render_code_resources(&entries, info_hash)?;
    let requirements = crate::blob::empty_requirements();

    let directory = CodeDirectory::adhoc(
        identifier.clone(),
        region.code_len,
        vec![
            (SpecialSlot::Info, info_hash),
            (SpecialSlot::Requirements, special_hash(&requirements)),
            (
                SpecialSlot::Resources,
                special_hash(resources_xml.as_bytes()),
            ),
        ],
        page_hashes(&executable[..region.code_len as usize]),
    );
    let superblob = crate::blob::SuperBlob {
        slots: vec![
            crate::blob::Slot {
                kind: crate::blob::CSSLOT_CODEDIRECTORY,
                bytes: directory.encode(),
            },
            crate::blob::Slot {
                kind: crate::blob::CSSLOT_REQUIREMENTS,
                bytes: requirements,
            },
            crate::blob::Slot {
                kind: crate::blob::CSSLOT_SIGNATURESLOT,
                bytes: crate::blob::empty_adhoc_wrapper(),
            },
        ],
    };
    let blob = superblob.emit();

    let resources_path = app_dir.join(SIGNATURE_DIR).join("CodeResources");
    let resources_dir = resources_path
        .parent()
        .ok_or_else(|| SignError::InputsUnreadable {
            path: SIGNATURE_DIR.to_owned(),
            detail: "the CodeResources path has no parent directory".to_owned(),
        })?;
    std::fs::create_dir_all(resources_dir).map_err(|error| SignError::InputsUnreadable {
        path: SIGNATURE_DIR.to_owned(),
        detail: error.to_string(),
    })?;
    write_atomic(&resources_path, resources_xml.as_bytes()).map_err(|error| {
        SignError::InputsUnreadable {
            path: SIGNATURE_DIR.to_owned(),
            detail: error.to_string(),
        }
    })?;
    let sealed = embedded::compose(&region, &executable, &blob)?;
    write_atomic(&executable_path, &sealed).map_err(|error| SignError::InputsUnreadable {
        path: format!("Contents/MacOS/{executable_name}"),
        detail: error.to_string(),
    })?;

    Ok(ResealReport {
        identifier,
        blob_sha256: hex(&Sha256::digest(&blob)),
        code_resources_sha256: hex(&Sha256::digest(resources_xml.as_bytes())),
        code_slots: embedded::narrow(directory.code_slots.len())?,
        special_slots: embedded::narrow(directory.special.len())?,
        mechanism: region.mechanism,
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
/// covers: everything except `Contents/Info.plist`, the executable
/// (`Contents/MacOS/**`) and `_CodeSignature` itself.
fn resource_entries(app_dir: &Path) -> SignResult<Vec<ResourceEntry>> {
    let tokens = walk_sorted(app_dir).map_err(|error| SignError::InputsUnreadable {
        path: app_dir.display().to_string(),
        detail: error.to_string(),
    })?;
    let mut entries = Vec::new();
    for token in &tokens {
        let rel = token.as_str();
        if rel == INFO_PLIST || rel.starts_with(MACOS_PREFIX) || rel.starts_with(SIGNATURE_DIR) {
            continue;
        }
        let path = app_dir.join(token.as_path());
        // The sorted walk carries directory tokens too; only files hash.
        if std::fs::metadata(&path).is_ok_and(|metadata| metadata.is_dir()) {
            continue;
        }
        let contents_rel =
            rel.strip_prefix("Contents/")
                .ok_or_else(|| SignError::InputsUnreadable {
                    path: rel.to_owned(),
                    detail: "the assembled tree must live under Contents/".to_owned(),
                })?;
        let bytes = std::fs::read(&path).map_err(|error| SignError::InputsUnreadable {
            path: rel.to_owned(),
            detail: error.to_string(),
        })?;
        entries.push(ResourceEntry {
            rel: contents_rel.to_owned(),
            sha1: crate::code_resources::sha1(&bytes),
            sha256: special_hash(&bytes),
        });
    }
    Ok(entries)
}

/// Extracts the `<string>` value of `key` from the canonical plist XML
/// subset `hbr-bundle` writes: `<key>NAME</key>` followed by the next
/// `<string>` element. The `Info.plist` is machine-written by the HM-11
/// synthesis; hand-authored extra XML between the two tags is not a
/// phase-2 shape and yields `None` (fail closed).
fn plist_string(info_plist: &[u8], key: &str) -> Option<String> {
    let text = std::str::from_utf8(info_plist).ok()?;
    let marker = format!("<key>{key}</key>");
    let key_at = text.find(&marker)?;
    let after_key = &text[key_at + marker.len()..];
    let open = after_key.find("<string>")?;
    let body = &after_key[open + "<string>".len()..];
    let close = body.find("</string>")?;
    Some(body[..close].to_owned())
}

/// Lowercase hex of a digest.
fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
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
        assert_eq!(hex(&[0x00, 0xAB]), "00ab");
    }
}
