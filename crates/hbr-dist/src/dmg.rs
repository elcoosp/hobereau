//! The dmg digest flow (HM-86 slice c): the content-tree digest the
//! dmg creation records and the verify compares — the deterministic
//! gate over the mounted image's tree — plus the `hdiutil` delegation
//! through the repo's sanctioned `hbr-exec` driver seam (HM-07 A1: the
//! only process spawns live in `crates/hbr-exec`), real on the macOS
//! lane and typed-refusing elsewhere, the same posture the stapler
//! delegation (HM-85 slice c) took.
//!
//! Plan pin, quoted verbatim from `milestones/HM-86.md`:
//!
//! > **A3** "DMG creation records a content-tree digest of the mounted
//! > image and verify compares tree digests."
//!
//! The `hdiutil create/attach` execution and the mounted-image reading
//! are the macOS T3 lane; the digest machinery, the record sidecar and
//! the comparison run on every host, and the delegation seam is pinned
//! with the scripted fake driver.

use std::path::Path;

use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use sha2::{Digest as _, Sha256};

use crate::error::{DistError, DistResult};

/// The SHA-256 hex digest of `bytes` (the lowercase hex the records
/// carry; built through `fmt::Write`, never `format!`-collected).
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The content-tree digest of one tree: the SHA-256 over the sorted
/// walk's per-entry records (path, mode, kind, content digest or link
/// target), the entry count and the total file size. Deterministic
/// across runs and roots — the same gate rule the zip and the pkg ride.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmgDigest {
    /// The SHA-256 hex digest over the tree's records.
    pub digest: String,
    /// The number of walked entries (files, directories, links).
    pub entries: usize,
    /// The total file size (directories and links carry 0).
    pub bytes: u64,
}

/// The sidecar record the dmg creation writes (the digest the verify
/// compares against). The on-disk shape is the JSON of this struct
/// next to the image (`<image>.hbr-digest.json`).
#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
struct DmgDigestFile {
    /// The record format tag (the versioned schema gate).
    format: String,
    /// The recorded digest.
    digest: String,
    /// The recorded entry count.
    entries: usize,
    /// The recorded total size.
    bytes: u64,
}

/// The verify outcome: the recorded and freshly computed digests (the
/// match is `true` on every `Ok` — a mismatch refuses typed instead).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmgVerification {
    /// The digest the record carries.
    pub recorded: String,
    /// The digest recomputed from the mounted tree.
    pub computed: String,
    /// The comparison outcome (`true` — a mismatch is the typed
    /// [`DistError::DmgDigestMismatch`]).
    pub matched: bool,
}

/// Computes the content-tree digest of `root`: the walk is the repo's
/// own `hbr_fs::walk_sorted` (links recorded, never followed); every
/// entry contributes `path \0 mode \0 kind \0 value \n` to the SHA-256,
/// where the value is the file content's digest, the link target, or
/// empty for a directory.
///
/// # Errors
///
/// [`DistError::DmgSourceInvalid`] when the tree is unreadable.
pub fn tree_digest(root: &Path) -> DistResult<DmgDigest> {
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| DistError::DmgSourceInvalid {
        detail: format!("the source tree {} is unreadable: {error}", root.display()),
    })?;
    let mut hasher = Sha256::new();
    let mut bytes = 0u64;
    for token in &tokens {
        let rel = token.as_path().to_string_lossy().replace('\\', "/");
        let from = root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::DmgSourceInvalid {
                detail: format!("the tree entry {} is unreadable: {error}", from.display()),
            })?;
        let (kind, mode, value) = if metadata.is_dir() {
            ("dir", crate::bom::real_mode(&metadata), String::new())
        } else if metadata.is_symlink() {
            let target =
                std::fs::read_link(&from).map_err(|error| DistError::DmgSourceInvalid {
                    detail: format!("the tree link {} is unreadable: {error}", from.display()),
                })?;
            ("link", 0o120_777, target.to_string_lossy().into_owned())
        } else {
            let data = std::fs::read(&from).map_err(|error| DistError::DmgSourceInvalid {
                detail: format!("the tree file {} is unreadable: {error}", from.display()),
            })?;
            bytes += u64::try_from(data.len()).unwrap_or(u64::MAX);
            let value = sha256_hex(&data);
            ("file", crate::bom::real_mode(&metadata), value)
        };
        hasher.update(rel.as_bytes());
        hasher.update(b"\0");
        hasher.update(format!("{mode:o}").as_bytes());
        hasher.update(b"\0");
        hasher.update(kind.as_bytes());
        hasher.update(b"\0");
        hasher.update(value.as_bytes());
        hasher.update(b"\n");
    }
    let digest = sha256_hex(&hasher.finalize());
    Ok(DmgDigest {
        digest,
        entries: tokens.len(),
        bytes,
    })
}

/// Records the content-tree digest next to `dmg_path` (the
/// `<image>.hbr-digest.json` sidecar) — the record half of the pin:
/// creation writes what the mounted image's tree hashed to.
///
/// # Errors
///
/// [`DistError::DmgSourceInvalid`] when the tree is unreadable or the
/// sidecar unwritable.
pub fn record_dmg_digest(dmg_path: &Path, source_root: &Path) -> DistResult<DmgDigest> {
    let digest = tree_digest(source_root)?;
    let file = DmgDigestFile {
        format: "hbr-dmg-digest/1".to_owned(),
        digest: digest.digest.clone(),
        entries: digest.entries,
        bytes: digest.bytes,
    };
    let sidecar = sidecar_path(dmg_path);
    let json =
        serde_json::to_string_pretty(&file).map_err(|error| DistError::DmgSourceInvalid {
            detail: format!("the digest record does not serialize: {error}"),
        })?;
    if let Some(parent) = sidecar.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DistError::DmgSourceInvalid {
            detail: format!(
                "the record parent {} is unwritable: {error}",
                parent.display()
            ),
        })?;
    }
    std::fs::write(&sidecar, json).map_err(|error| DistError::DmgSourceInvalid {
        detail: format!("the record {} is unwritable: {error}", sidecar.display()),
    })?;
    Ok(digest)
}

/// Verifies the image at `dmg_path` against `mounted_root` (the tree
/// the image mounts at): the recorded digest is recomputed over the
/// mounted tree and compared — a mismatch refuses typed
/// ([`DistError::DmgDigestMismatch`]), a match reports the two digests.
///
/// # Errors
///
/// [`DistError::DmgSourceInvalid`] when the record or the tree does
/// not read, [`DistError::DmgDigestMismatch`] when the digests differ.
pub fn verify_dmg_digest(dmg_path: &Path, mounted_root: &Path) -> DistResult<DmgVerification> {
    let bad = |detail: String| DistError::DmgSourceInvalid { detail };
    let sidecar = sidecar_path(dmg_path);
    let json = std::fs::read_to_string(&sidecar).map_err(|error| {
        bad(format!(
            "the record {} is unreadable: {error}",
            sidecar.display()
        ))
    })?;
    let file: DmgDigestFile = serde_json::from_str(&json)
        .map_err(|error| bad(format!("the record does not parse: {error}")))?;
    if file.format != "hbr-dmg-digest/1" {
        return Err(bad(format!(
            "the record format {} is undocumented",
            file.format
        )));
    }
    let computed = tree_digest(mounted_root)?;
    if file.digest != computed.digest {
        return Err(DistError::DmgDigestMismatch {
            recorded: file.digest,
            computed: computed.digest,
        });
    }
    Ok(DmgVerification {
        recorded: file.digest,
        computed: computed.digest,
        matched: true,
    })
}

/// The sidecar path of `dmg_path` (`<stem>.hbr-digest.json`).
fn sidecar_path(dmg_path: &Path) -> std::path::PathBuf {
    dmg_path.with_extension("hbr-digest.json")
}

/// The outcome of a successful `hdiutil create`: the argv that ran, the
/// exit status and the captured output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DmgOutcome {
    /// The tool invocation (the documented `hdiutil create` argv).
    pub argv: Vec<String>,
    /// The tool's exit status (0).
    pub exit: i32,
    /// The captured stdout/stderr text (empty on a quiet run).
    pub detail: String,
}

/// The dmg delegate: drives `hdiutil` through any [`ToolDriver`] — the
/// real spawn on the macOS lane, the scripted fake (and goldens) on the
/// T2 lane, a typed refusal on hosts without the tool.
pub struct DmgDelegate<D: ToolDriver> {
    driver: D,
}

impl<D: ToolDriver> DmgDelegate<D> {
    /// Builds the delegate over `driver`.
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// Creates the image (`hdiutil create -srcfolder <root> -volname
    /// <name> -format UDZO <dmg>`); the caller records the digest over
    /// the source tree with [`record_dmg_digest`] — the mounted-image
    /// digest equals the source digest the creation copies.
    ///
    /// # Errors
    ///
    /// [`DistError::DmgUnavailable`] when the spawn cannot run (the
    /// Linux lane), [`DistError::DmgFailed`] when the tool itself exits
    /// non-zero.
    pub fn create(&self, dmg_path: &Path, source_root: &Path) -> DistResult<DmgOutcome> {
        let volume = dmg_path
            .file_stem()
            .and_then(std::ffi::OsStr::to_str)
            .unwrap_or("volume")
            .to_owned();
        let argv = vec![
            "hdiutil".to_owned(),
            "create".to_owned(),
            "-srcfolder".to_owned(),
            source_root.display().to_string(),
            "-volname".to_owned(),
            volume,
            "-format".to_owned(),
            "UDZO".to_owned(),
            dmg_path.display().to_string(),
        ];
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let request = ToolRequest::new(
            &refs,
            dmg_path.parent().unwrap_or(Path::new(".")),
            "dmg-create",
        );
        let response =
            self.driver
                .run(&request)
                .map_err(|diagnostic| DistError::DmgUnavailable {
                    detail: diagnostic.message().to_owned(),
                })?;
        let detail = captured_detail(&response);
        if response.exit != 0 {
            return Err(DistError::DmgFailed {
                exit: response.exit,
                detail,
            });
        }
        Ok(DmgOutcome {
            argv,
            exit: response.exit,
            detail,
        })
    }
}

/// The captured stdout/stderr text of `response` (lossy — the tool's
/// own diagnostics text).
fn captured_detail(response: &ToolResponse) -> String {
    let mut detail = String::from_utf8_lossy(&response.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&response.stderr);
    if !stderr.is_empty() {
        if !detail.is_empty() {
            detail.push('\n');
        }
        detail.push_str(&stderr);
    }
    detail
}
