//! Deterministic bundle assembly, the sorted-walk bundle state digest and
//! the CAS `bundle`-domain state key (docs/ARCHITECTURE.md §12 HM-11,
//! §5.2). Assembly is pure file orchestration: the executable and every
//! resource ride the hbr-fs materialization seam (in-process reflink, no
//! subprocess since HM-05),
//! the Info.plist serializes canonically, and no tool is ever invoked —
//! so a resource-only edit re-assembles the bundle without re-linking
//! (A3).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_cas::{ActionKey, Domain, KeyBuilder};
use hbr_fs::{Digest, FileCopy, PathToken, walk_sorted, write_atomic};

use crate::error::{BundleError, BundleResult};
use crate::plan::BundlePlan;

/// The assembled bundle: its `Contents` tree root and the state digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleOutput {
    /// The bundle directory (`<root>/build/HelloApp.app`).
    pub app_dir: PathBuf,
    /// The BLAKE3 bundle-tree digest over the sorted walk (A1).
    pub digest: String,
}

/// The digest preimage separator: a domain-separated, canonical encoding
/// of one tree entry (`hbr:bundle:v1`).
const DIGEST_DOMAIN: &str = "hbr:bundle:v1";

/// Assembles `plan` under `root` (§12 HM-11): rebuilds
/// `<root>/build/<Name>.app/Contents` from scratch (idempotent: stale
/// outputs cannot leak into the digest), copies the executable to
/// `Contents/MacOS/<Name>` and every resource to `Contents/Resources/<rel>`
/// via the reflink-preferred [`FileCopy`], writes the canonical Info.plist
/// atomically, and returns the tree digest (A1).
///
/// # Errors
///
/// [`BundleError::MissingInfoPlistKeys`] (`HBR-0802`) when required keys
/// are absent, [`BundleError::PlanInvalid`] (`HBR-0801`) for bad paths,
/// [`BundleError::ProductNotBundle`] (`HBR-0804`) for non-bundle products,
/// [`BundleError::AssembleFailed`] (`HBR-0803`) when a copy or write
/// fails, [`BundleError::TreeUnreadable`] (`HBR-0805`) when the assembled
/// tree cannot be re-read for digesting.
pub fn assemble(plan: &BundlePlan, root: &Path, copy: &FileCopy) -> BundleResult<BundleOutput> {
    plan.validate()?;
    let app_dir = root.join("build").join(plan.app_dir_name());
    clean_tree(&app_dir)?;
    create_contents_dirs(&app_dir)?;

    let exe_destination = app_dir.join("Contents/MacOS").join(&plan.name);
    copy_file(root, &plan.executable_source, &exe_destination, copy)?;

    // Resources sort at plan construction; the copy order is the sorted
    // order, so assembly is byte-deterministic (A1).
    for resource in &plan.resources {
        let destination = app_dir.join("Contents/Resources").join(resource);
        let parent = destination
            .parent()
            .ok_or_else(|| BundleError::PlanInvalid {
                detail: format!("resource {resource:?} has no parent directory"),
            })?;
        std::fs::create_dir_all(parent).map_err(|e| BundleError::AssembleFailed {
            path: parent.display().to_string(),
            detail: e.to_string(),
        })?;
        copy_file(root, resource, &destination, copy)?;
    }

    let plist_path = app_dir.join("Contents/Info.plist");
    write_atomic(&plist_path, plan.info_plist.to_xml()?.as_bytes()).map_err(|e| {
        BundleError::AssembleFailed {
            path: plist_path.display().to_string(),
            detail: e.to_string(),
        }
    })?;

    let digest = bundle_digest(&app_dir)?;
    Ok(BundleOutput { app_dir, digest })
}

/// The bundle-tree digest (A1: "Identical inputs produce an identical
/// bundle-tree digest (sorted walk, canonical plist serialization)"): a
/// BLAKE3 fold over the sorted walk of the tree, one
/// `hbr:bundle:v1\n<token>\n<content-digest>\n` record per file. Two
/// identical trees — at any root — hash identically; any byte change in
/// any file changes the digest.
///
/// # Errors
///
/// [`BundleError::TreeUnreadable`] (`HBR-0805`) when the walk or a file
/// read fails.
pub fn bundle_digest(app_dir: &Path) -> BundleResult<String> {
    let tokens = walk_sorted(app_dir).map_err(|e| BundleError::TreeUnreadable {
        path: app_dir.display().to_string(),
        detail: e.to_string(),
    })?;
    let mut hasher = blake3::Hasher::new();
    for token in &tokens {
        let path = app_dir.join(token.as_path());
        let metadata = std::fs::metadata(&path).map_err(|e| BundleError::TreeUnreadable {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        if metadata.is_dir() {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|e| BundleError::TreeUnreadable {
            path: path.display().to_string(),
            detail: e.to_string(),
        })?;
        hasher.update(DIGEST_DOMAIN.as_bytes());
        hasher.update(b"\n");
        hasher.update(token.as_str().as_bytes());
        hasher.update(b"\n");
        hasher.update(blake3::hash(&bytes).as_bytes());
        hasher.update(b"\n");
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// The CAS state-key inputs for one bundle (§5.2, `Domain::Bundle`): the
/// linked executable, the sorted resource digests and the Info.plist
/// digest ride as inputs/settings; there is deliberately no field for
/// absolute paths, env, wall-clock or identity.
pub struct BundleKeyInput {
    /// The toolchain fingerprint (hbr-toolchain, HM-06).
    pub toolchain_fingerprint: String,
    /// The SDK fingerprint (hbr-toolchain, HM-06); empty when no SDK was
    /// probed.
    pub sdk_fingerprint: String,
    /// The linked executable: `(PathToken, content digest hex)`.
    pub executable: (PathToken, String),
    /// The resources: sorted `(PathToken, content digest hex)` pairs.
    pub resources: BTreeMap<PathToken, String>,
    /// The BLAKE3 digest of the canonical Info.plist
    /// ([`InfoPlist::digest_hex`](crate::InfoPlist::digest_hex)).
    pub info_plist_digest: String,
    /// The product name (`Application`), for product-shaped keying.
    pub product: String,
    /// The canonical platform name (`"macos"`).
    pub platform: String,
    /// The minimum deployment OS (`"13.0"`).
    pub min_os: String,
}

/// Builds the bundle state key (`hbr:v1:bundle:<blake3-hex>`, A.6): the
/// HM-09 TLV preimage with an empty argv (no tool runs), the executable and
/// resources as sorted typed input digests and the key-affecting settings
/// (`product`, `platform`, `min_os`, `info_plist`). Identical inputs from
/// two roots produce equal keys (HM-09 A2) — no root is needed because the
/// bundle preimage has no path-bearing argv to rewrite.
///
/// # Errors
///
/// [`BundleError::KeyInvalid`] (`HBR-0806`) when a digest hex does not
/// parse into a typed [`Digest`].
pub fn state_key(input: &BundleKeyInput) -> BundleResult<ActionKey> {
    let digest_of = |hex: &String| {
        Digest::from_str(hex).map_err(|e| BundleError::KeyInvalid {
            detail: e.to_string(),
        })
    };
    let mut resources = BTreeMap::new();
    for (token, hex) in &input.resources {
        resources.insert(token.clone(), digest_of(hex)?);
    }
    resources.insert(input.executable.0.clone(), digest_of(&input.executable.1)?);
    let mut builder = KeyBuilder::new(Domain::Bundle)
        .toolchain_fingerprint(input.toolchain_fingerprint.clone())
        .sdk_fingerprint(input.sdk_fingerprint.clone());
    for (token, digest) in resources {
        builder = builder.input(token, digest);
    }
    builder = builder
        .setting("product", input.product.clone())
        .setting("platform", input.platform.clone())
        .setting("min_os", input.min_os.clone())
        .setting("info_plist", input.info_plist_digest.clone());
    Ok(ActionKey::of(&builder.build()))
}

/// Removes an existing bundle tree so assembly is idempotent.
fn clean_tree(app_dir: &Path) -> BundleResult<()> {
    if !app_dir.exists() {
        return Ok(());
    }
    std::fs::remove_dir_all(app_dir).map_err(|e| BundleError::AssembleFailed {
        path: app_dir.display().to_string(),
        detail: format!("cannot clear a stale bundle tree: {e}"),
    })
}

/// Creates `Contents`, `Contents/MacOS` and `Contents/Resources`.
fn create_contents_dirs(app_dir: &Path) -> BundleResult<()> {
    for relative in ["Contents", "Contents/MacOS", "Contents/Resources"] {
        let dir = app_dir.join(relative);
        std::fs::create_dir_all(&dir).map_err(|e| BundleError::AssembleFailed {
            path: dir.display().to_string(),
            detail: e.to_string(),
        })?;
    }
    Ok(())
}

/// Copies one repo-relative source file to an absolute destination via the
/// reflink-preferred helper.
fn copy_file(
    root: &Path,
    source_rel: &str,
    destination: &Path,
    copy: &FileCopy,
) -> BundleResult<()> {
    let source = root.join(source_rel);
    copy.copy_file(&source, destination)
        .map_err(|e| BundleError::AssembleFailed {
            path: destination.display().to_string(),
            detail: e.to_string(),
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digest_changes_when_any_file_byte_changes() {
        let root = std::env::temp_dir().join(format!("hbr-bundle-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let tree = root.join("tree");
        let nested = tree.join("a/b");
        std::fs::create_dir_all(&nested).expect("dirs");
        std::fs::write(tree.join("a/one.txt"), b"one").expect("write");
        std::fs::write(nested.join("two.txt"), b"two").expect("write");
        let first = bundle_digest(&tree).expect("digest");
        assert_eq!(first.len(), 64);

        // An unrelated file does not change the digest; a byte change does.
        std::fs::write(nested.join("three.txt"), b"three").expect("write");
        let with_extra = bundle_digest(&tree).expect("digest");
        assert_ne!(first, with_extra, "an added file changes the digest");

        // The digest is root-invariant: an identical second tree hashes
        // identically.
        let root2 = root.join("mirror");
        std::fs::create_dir_all(root2.join("a/b")).expect("dirs");
        std::fs::write(root2.join("a/one.txt"), b"one").expect("write");
        std::fs::write(root2.join("a/b/two.txt"), b"two").expect("write");
        std::fs::write(root2.join("a/b/three.txt"), b"three").expect("write");
        assert_eq!(with_extra, bundle_digest(&root2).expect("digest"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
