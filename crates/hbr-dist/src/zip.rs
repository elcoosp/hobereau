//! The deterministic zip writer and reader (HM-86 slice a): a general
//! ZIP container over a source tree, written so identical trees yield
//! identical bytes across runs and roots — sorted entries, fixed DOS
//! timestamps, store-method payloads (CRC-32 in the header, no data
//! descriptor) — and carrying the modes the tree actually has: the
//! executable bit, private files, read-only files, directory modes and
//! symlinks (the target rides as the entry payload) all round-trip.
//! The HM-83 IPA producer deliberately fixes its modes (that is its
//! own pin); this writer is the general one whose pin is preservation.
//!
//! Plan pin, quoted verbatim from `milestones/HM-86.md`:
//!
//! > **A1** "Zip archives are byte-identical across runs and roots and
//! > preserve symlinks, modes and the executable bit."
//!
//! Tradeoff (reported in the PR body): the store method keeps the
//! container deterministic without pulling a compression dependency —
//! the pin demands byte-identity, not compression ratio; the same
//! fixed-settings choice the HM-83 IPA producer made. The container
//! engine (the renderer and the CRC-32) lives here and the IPA writer
//! rides it, so there is exactly one zip implementation in the crate.

use std::path::Path;

use crate::error::{DistError, DistResult};

/// The local file header signature.
pub(crate) const LOCAL_SIG: u32 = 0x0403_4b50;
/// The central directory header signature.
pub(crate) const CENTRAL_SIG: u32 = 0x0201_4b50;
/// The end-of-central-directory signature.
pub(crate) const EOCD_SIG: u32 = 0x0605_4b50;
/// The fixed DOS timestamp of every entry: 1980-01-01 00:00:00 (the DOS
/// epoch floor; the C.3 rule — no wall clock inside deterministic
/// artifacts).
pub(crate) const DOS_TIME: u16 = 0;
pub(crate) const DOS_DATE: u16 = 0x0021;
/// The `version made by` field: the upper byte names Unix (3), the
/// lower the spec version 2.0 (20).
pub(crate) const VERSION_MADE_BY: u16 = (3 << 8) | 0o24;
/// The `version needed to extract` field: 2.0 (directories, symlinks).
pub(crate) const VERSION_NEEDED: u16 = 20;
/// The record boundary's mode mask separating the file-type bits from
/// the permissions, and the file-type bits of a symlink record (the
/// escape detector, HM-123 A2).
const RECORD_MODE_FORMAT_MASK: u32 = 0o170_000;
const RECORD_MODE_SYMLINK: u32 = 0o120_000;
/// The fixed Unix modes the non-Unix fallback carries (never
/// metadata-derived — the platform reports none): the upper word is
/// the file-type bits, the lower the permissions.
#[cfg(not(unix))]
const MODE_DIR: u32 = 0o40755;
#[cfg(not(unix))]
const MODE_FILE: u32 = 0o100_644;
/// A symlink record always carries the conventional `0120777`: the
/// link's own permission bits are meaningless, and the hosts disagree
/// on them (Linux reports 0777, macOS 0755), so the archive stays
/// byte-identical across platforms.
const MODE_SYMLINK: u32 = 0o120_777;

/// One zip entry: the archive-relative name, the payload bytes, the
/// external attributes' upper word (the Unix mode). The in-memory
/// constructor [`ZipEntry::file`] fixes the same mode the non-Unix
/// walk fallback fixes (in-memory entries carry no filesystem
/// metadata to derive one from).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipEntry {
    /// The archive-relative entry name (directories keep the trailing
    /// slash).
    pub name: String,
    /// The payload bytes (empty for a directory record).
    pub data: Vec<u8>,
    /// The Unix mode the external attributes carry.
    pub mode: u32,
}

impl ZipEntry {
    /// A regular-file entry with the fixed mode `0o100_644` (the same
    /// constant the non-Unix walk fallback fixes — in-memory entries
    /// have no metadata to derive a real mode from).
    #[must_use]
    pub fn file(name: &str, data: Vec<u8>) -> Self {
        Self {
            name: name.to_owned(),
            data,
            mode: 0o100_644,
        }
    }
}

/// The layout the writer produced: the sorted zip entry names (the
/// deterministic order A1 pins).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipLayout {
    /// The zip entry names, sorted, rooted at `prefix`.
    pub entries: Vec<String>,
}

/// One record the reader parsed back: the entry name, the Unix mode
/// the external attributes carry, and the payload bytes (`None` for a
/// directory entry — only directories carry none).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZipRecord {
    /// The entry name, with the trailing slash directories keep.
    pub name: String,
    /// The Unix mode (file-type bits + permissions) the central
    /// directory's external attributes carry.
    pub mode: u32,
    /// The entry's bytes: the file content, the symlink target for a
    /// link, `None` for a directory.
    pub data: Option<Vec<u8>>,
}

/// The CRC-32 (IEEE 802.3 reflected, polynomial `0xEDB88320`) of the
/// payload bytes — the checksum the zip headers carry.
pub(crate) fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// The Unix mode the entry carries. Unix trees report their real mode
/// (the executable bit, the private and read-only files, the
/// directory bits — exactly what A1 preserves). Off Unix the platform
/// reports no mode, so the fixed non-Unix fallbacks ride (documented,
/// never invented from partial metadata).
#[cfg(unix)]
fn entry_mode(metadata: &std::fs::Metadata) -> u32 {
    use std::os::unix::fs::MetadataExt;
    metadata.mode()
}

/// The non-Unix fallback modes: the entry kind decides the fixed
/// value (the same constants the IPA producer fixes).
#[cfg(not(unix))]
fn entry_mode(kind: EntryKind) -> u32 {
    match kind {
        EntryKind::Dir => MODE_DIR,
        EntryKind::Link => MODE_SYMLINK,
        EntryKind::File => MODE_FILE,
    }
}

/// Writes the deterministic zip of `root` (with the entry names
/// prefixed by `prefix`, empty for a root-level archive) to
/// `zip_path`: every file, directory and symlink of the tree rides as
/// one entry, sorted, with the fixed timestamp and the tree's real
/// mode. The walk is the repo's own `hbr_fs::walk_sorted` — links are
/// recorded, never followed.
///
/// # Errors
///
/// [`DistError::ZipSourceInvalid`] when the source tree is unreadable
/// or the target unwritable.
pub fn write_zip(zip_path: &Path, root: &Path, prefix: &str) -> DistResult<ZipLayout> {
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| DistError::ZipSourceInvalid {
        detail: format!("the tree {} is unreadable: {error}", root.display()),
    })?;
    let mut entries = Vec::with_capacity(tokens.len());
    for token in &tokens {
        let rel = token.as_path().to_string_lossy().replace('\\', "/");
        let from = root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::ZipSourceInvalid {
                detail: format!("the tree entry {} is unreadable: {error}", from.display()),
            })?;
        let name = if prefix.is_empty() {
            rel
        } else {
            format!("{prefix}/{rel}")
        };
        if metadata.is_dir() {
            entries.push(ZipEntry {
                name: format!("{name}/"),
                data: Vec::new(),
                mode: entry_mode(&metadata),
            });
        } else if metadata.is_symlink() {
            let target =
                std::fs::read_link(&from).map_err(|error| DistError::ZipSourceInvalid {
                    detail: format!("the tree link {} is unreadable: {error}", from.display()),
                })?;
            entries.push(ZipEntry {
                name,
                data: target.to_string_lossy().into_owned().into_bytes(),
                mode: MODE_SYMLINK,
            });
        } else {
            let data = std::fs::read(&from).map_err(|error| DistError::ZipSourceInvalid {
                detail: format!("the tree file {} is unreadable: {error}", from.display()),
            })?;
            entries.push(ZipEntry {
                name,
                data,
                mode: entry_mode(&metadata),
            });
        }
    }
    // The walk yields sorted tokens; the sorted entry names keep the
    // container deterministic (the same tree sorts the same way).
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let bytes = render_zip(&entries);
    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DistError::ZipSourceInvalid {
            detail: format!("the zip parent {} is unwritable: {error}", parent.display()),
        })?;
    }
    std::fs::write(zip_path, &bytes).map_err(|error| DistError::ZipSourceInvalid {
        detail: format!("the zip {} is unwritable: {error}", zip_path.display()),
    })?;
    Ok(ZipLayout {
        entries: entries.into_iter().map(|entry| entry.name).collect(),
    })
}

/// Writes the caller-ordered zip of in-memory `entries` to `zip_path`:
/// the record order is exactly the caller's (the sorted writer above is
/// the default for directory trees; this variant exists for producers
/// whose container contract names the first record — the HM-124 support
/// bundle opens with the reviewed manifest). Every name passes the same
/// record-boundary validation the reader enforces (HM-123 A2): empty,
/// absolute and parent-directory names refuse before any byte lands.
///
/// # Errors
///
/// [`DistError::ZipEntryUnsafe`] when an entry name fails the boundary
/// validation; [`DistError::ZipSourceInvalid`] when the target is
/// unwritable.
pub fn write_zip_entries(zip_path: &Path, entries: &[ZipEntry]) -> DistResult<ZipLayout> {
    for entry in entries {
        validate_entry_name(&entry.name)?;
    }
    let bytes = render_zip(entries);
    if let Some(parent) = zip_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DistError::ZipSourceInvalid {
            detail: format!("the zip parent {} is unwritable: {error}", parent.display()),
        })?;
    }
    std::fs::write(zip_path, &bytes).map_err(|error| DistError::ZipSourceInvalid {
        detail: format!("the zip {} is unwritable: {error}", zip_path.display()),
    })?;
    Ok(ZipLayout {
        entries: entries.iter().map(|entry| entry.name.clone()).collect(),
    })
}

/// Renders the zip container: local headers + payloads, the central
/// directory, the EOCD. Store method, no data descriptors (the CRC and
/// sizes sit in every header, known before rendering).
pub(crate) fn render_zip(entries: &[ZipEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut offset = 0u32;
    for entry in entries {
        let crc = crc32(&entry.data);
        let size = u32::try_from(entry.data.len()).unwrap_or(u32::MAX);
        let name = entry.name.as_bytes();
        let local_at = offset;
        // The local file header (30 bytes + name): no general-purpose
        // flag bits, no extra field, no data descriptor.
        out.extend_from_slice(&LOCAL_SIG.to_le_bytes());
        out.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // store method
        out.extend_from_slice(&DOS_TIME.to_le_bytes());
        out.extend_from_slice(&DOS_DATE.to_le_bytes());
        out.extend_from_slice(&crc.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);
        let name_len = u32::try_from(name.len()).unwrap_or(u32::MAX);
        offset = offset.saturating_add(30 + name_len + size);

        // The central directory header (46 bytes + name).
        directory.extend_from_slice(&CENTRAL_SIG.to_le_bytes());
        directory.extend_from_slice(&VERSION_MADE_BY.to_le_bytes());
        directory.extend_from_slice(&VERSION_NEEDED.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes()); // store method
        directory.extend_from_slice(&DOS_TIME.to_le_bytes());
        directory.extend_from_slice(&DOS_DATE.to_le_bytes());
        directory.extend_from_slice(&crc.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&size.to_le_bytes());
        directory.extend_from_slice(&u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes()); // extra
        directory.extend_from_slice(&0u16.to_le_bytes()); // comment
        directory.extend_from_slice(&0u16.to_le_bytes()); // disk start
        directory.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
        directory.extend_from_slice(&(entry.mode << 0x10).to_le_bytes());
        directory.extend_from_slice(&local_at.to_le_bytes());
        directory.extend_from_slice(name);
    }
    let directory_offset = offset;
    let directory_size = u32::try_from(directory.len()).unwrap_or(u32::MAX);
    out.extend_from_slice(&directory);
    let count = u16::try_from(entries.len()).unwrap_or(u16::MAX);
    // The EOCD (22 bytes, no comment).
    out.extend_from_slice(&EOCD_SIG.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // this disk
    out.extend_from_slice(&0u16.to_le_bytes()); // cd disk
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&directory_size.to_le_bytes());
    out.extend_from_slice(&directory_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment length
    out
}

/// Reads a stored-method zip container the writer produces: every
/// entry's name, Unix mode and payload bytes (directories carry no
/// payload — their record's `data` is `None`). The CRC of every entry
/// is verified against its header, so the parse-back is the round-trip
/// proof the A1 pin rides.
///
/// # Errors
///
/// [`DistError::ZipContainerUnreadable`] when the container does not
/// parse (short EOCD, bad signature) or an entry is deflate-compressed
/// (not the store method) or fails its CRC.
///
/// Validates one entry name at the record boundary (HM-123 A2): the
/// traversal and absolute-path refusals every extractor downstream
/// inherits. Directories keep their trailing slash; the check strips it
/// before testing components.
///
/// # Errors
///
/// [`DistError::ZipEntryUnsafe`] when the name is empty, absolute, or
/// carries a parent-directory component.
fn validate_entry_name(name: &str) -> DistResult<()> {
    let base = name.strip_suffix('/').unwrap_or(name);
    if base.is_empty() {
        return Err(DistError::ZipEntryUnsafe {
            detail: "the entry name is empty".to_owned(),
        });
    }
    if base.starts_with('/') {
        return Err(DistError::ZipEntryUnsafe {
            detail: format!("the entry name {base:?} is an absolute path"),
        });
    }
    if base.split('/').any(|part| part == "..") {
        return Err(DistError::ZipEntryUnsafe {
            detail: format!("the entry name {base:?} carries a parent-directory component"),
        });
    }
    Ok(())
}

/// Validates a symlink record's target (HM-123 A2): a target that is
/// absolute or climbs out of the extraction root is the symlink-escape
/// shape, refused before any consumer could extract through it.
///
/// # Errors
///
/// [`DistError::ZipEntryUnsafe`] when the target is empty, absolute, or
/// carries a parent-directory component.
fn validate_symlink_target(name: &str, target: &str) -> DistResult<()> {
    if target.is_empty() {
        return Err(DistError::ZipEntryUnsafe {
            detail: format!("the symlink {name:?} carries an empty target"),
        });
    }
    if target.starts_with('/') {
        return Err(DistError::ZipEntryUnsafe {
            detail: format!(
                "the symlink {name:?} escapes the tree: its target {target:?} is absolute"
            ),
        });
    }
    if target.split('/').any(|part| part == "..") {
        return Err(DistError::ZipEntryUnsafe {
            detail: format!(
                "the symlink {name:?} escapes the tree: its target {target:?} climbs out \
                 with parent-directory components"
            ),
        });
    }
    Ok(())
}

/// The record-layer hardening (HM-123 A2): one call validates a parsed
/// record before it can reach any extractor — the name must stay inside
/// the root, and a symlink record's target must stay inside it too.
fn validate_record(record: &ZipRecord) -> DistResult<()> {
    validate_entry_name(&record.name)?;
    let is_symlink = record.mode & RECORD_MODE_FORMAT_MASK == RECORD_MODE_SYMLINK;
    if is_symlink {
        let target = record.data.as_deref().unwrap_or(&[]);
        let target = std::str::from_utf8(target).map_err(|_| DistError::ZipEntryUnsafe {
            detail: format!("the symlink {:?} target is not UTF-8", record.name),
        })?;
        validate_symlink_target(&record.name, target)?;
    }
    Ok(())
}

/// Reads the stored-method zip at `path` back into its records, with
/// the HM-123 A2 record-boundary hardening: every parsed record is
/// validated before it lands, so a hostile container (a traversal or
/// absolute entry name, a symlink record whose target escapes) refuses
/// typed instead of reaching any extractor downstream.
///
/// # Errors
///
/// [`DistError::ZipContainerUnreadable`] when the container does not
/// parse (short EOCD, bad signature) or an entry is deflate-compressed
/// (not the store method) or fails its CRC; [`DistError::ZipEntryUnsafe`]
/// (`HBR-1531`) when a record's name or symlink target is hostile.
///
/// # Panics
///
/// None for well-formed containers: the EOCD scan bounds the 22-byte
/// tail and every central-directory field read is checked, so the
/// fixed-width `try_into` conversions are infallible by construction.
pub fn read_zip(path: &Path) -> DistResult<Vec<ZipRecord>> {
    let bytes = std::fs::read(path).map_err(|error| DistError::ZipContainerUnreadable {
        detail: format!("the zip {} is unreadable: {error}", path.display()),
    })?;
    if bytes.len() < 22 {
        return Err(DistError::ZipContainerUnreadable {
            detail: format!("the zip {} is too short for an EOCD", path.display()),
        });
    }
    // The EOCD: scan back over a (comment-free) tail.
    let end = bytes.len();
    let mut eocd = None;
    for at in (0..=end - 22).rev() {
        if bytes[at..at + 4] == EOCD_SIG.to_le_bytes() {
            eocd = Some(at);
            break;
        }
    }
    let Some(eocd) = eocd else {
        return Err(DistError::ZipContainerUnreadable {
            detail: format!("the zip {} carries no EOCD signature", path.display()),
        });
    };
    // The EOCD scan bounds the tail (eocd <= len - 22), so these field
    // reads are in-bounds; the `try_into` on the fixed-width slices is
    // the checked shape.
    let tail = bytes
        .get(eocd..eocd + 22)
        .ok_or_else(|| DistError::ZipContainerUnreadable {
            detail: format!("the zip {} EOCD is truncated", path.display()),
        })?;
    let count = u16::from_le_bytes(tail[10..12].try_into().expect("u16 field")) as usize;
    let directory = u32::from_le_bytes(tail[16..20].try_into().expect("u32 field")) as usize;
    let mut found = Vec::new();
    let mut at = directory;
    for _ in 0..count {
        if bytes
            .get(at..at + 4)
            .is_none_or(|sig| *sig != CENTRAL_SIG.to_le_bytes())
        {
            return Err(DistError::ZipContainerUnreadable {
                detail: format!("the zip central directory ends early at {at}"),
            });
        }
        let method = u16::from_le_bytes(bytes[at + 10..at + 12].try_into().expect("method"));
        let crc = u32::from_le_bytes(bytes[at + 16..at + 20].try_into().expect("crc"));
        let size = u32::from_le_bytes(bytes[at + 24..at + 28].try_into().expect("size"));
        let name_len = u16::from_le_bytes(bytes[at + 28..at + 30].try_into().expect("len"));
        let extra_len = u16::from_le_bytes(bytes[at + 30..at + 32].try_into().expect("extra"));
        let comment_len = u16::from_le_bytes(bytes[at + 32..at + 34].try_into().expect("comment"));
        let attrs = u32::from_le_bytes(bytes[at + 38..at + 42].try_into().expect("attrs"));
        let local = u32::from_le_bytes(bytes[at + 42..at + 46].try_into().expect("local"));
        let name = String::from_utf8(bytes[at + 46..at + 46 + name_len as usize].to_vec())
            .map_err(|_| DistError::ZipContainerUnreadable {
                detail: format!("the zip entry name at {at} is not UTF-8"),
            })?;
        at += 46 + name_len as usize + extra_len as usize + comment_len as usize;
        let is_directory = name.ends_with('/');
        if is_directory {
            // The record boundary validates before the record lands
            // (HM-123 A2): a hostile name never reaches an extractor.
            let record = ZipRecord {
                name,
                mode: attrs >> 0x10,
                data: None,
            };
            validate_record(&record)?;
            found.push(record);
            continue; // directory entry
        }
        if method != 0 {
            return Err(DistError::ZipContainerUnreadable {
                detail: format!(
                    "the zip entry {name:?} is deflate-compressed (method {method}); the \
                     reader reads the stored containers hobereau writes"
                ),
            });
        }
        let data_at = local as usize + 30 + name_len as usize + extra_len as usize;
        let data_end = data_at + size as usize;
        let Some(data) = bytes.get(data_at..data_end) else {
            return Err(DistError::ZipContainerUnreadable {
                detail: format!("the zip entry {name:?} payload ends early"),
            });
        };
        if crc32(data) != crc {
            return Err(DistError::ZipContainerUnreadable {
                detail: format!("the zip entry {name:?} fails its CRC"),
            });
        }
        let record = ZipRecord {
            name,
            mode: attrs >> 0x10,
            data: Some(data.to_vec()),
        };
        validate_record(&record)?;
        found.push(record);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{DOS_DATE, DOS_TIME, VERSION_MADE_BY, VERSION_NEEDED, ZipEntry, crc32, render_zip};
    use crate::error::DistError;
    use std::path::{Path, PathBuf};

    /// The per-test scratch path (the suite never writes outside the
    /// tempdir-shaped scratch file it cleans up; the counter keeps the
    /// parallel test runs out of each other's files without a clock).
    fn scratch_path(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let unique = COUNTER.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "hbr-dist-zip-hm123-{label}-{}-{unique}",
            std::process::id()
        ))
    }

    /// HM-123 A2: "Archive extraction rejects path traversal, absolute
    /// paths and symlink escapes (tests for zip, tar, xip, xar)." — the
    /// record-boundary half: a hostile container rendered by the crate's
    /// own engine carries a `..` entry name and the reader refuses.
    #[test]
    fn a2_the_reader_refuses_parent_directory_entry_names() {
        let path = scratch_path("traversal");
        let bytes = render_zip(&[ZipEntry {
            name: "Payload/MyApp.app/../../evil".to_owned(),
            data: b"nope".to_vec(),
            mode: 0o100_644,
        }]);
        std::fs::write(&path, &bytes).expect("the hostile container writes");
        let error = super::read_zip(Path::new(&path)).expect_err("the traversal refuses");
        std::fs::remove_file(&path).expect("the scratch container cleans up");
        match &error {
            DistError::ZipEntryUnsafe { detail } => {
                assert!(
                    detail.contains("parent-directory"),
                    "the refusal names the traversal: {detail}"
                );
            }
            other => panic!("expected ZipEntryUnsafe, got {other:?}"),
        }
    }

    /// HM-123 A2, the absolute-path half: an entry named `/etc/evil`
    /// refuses at the record boundary.
    #[test]
    fn a2_the_reader_refuses_absolute_entry_names() {
        let path = scratch_path("absolute");
        let bytes = render_zip(&[ZipEntry {
            name: "/etc/evil".to_owned(),
            data: b"nope".to_vec(),
            mode: 0o100_644,
        }]);
        std::fs::write(&path, &bytes).expect("the hostile container writes");
        let error = super::read_zip(Path::new(&path)).expect_err("the absolute refuses");
        std::fs::remove_file(&path).expect("the scratch container cleans up");
        match &error {
            DistError::ZipEntryUnsafe { detail } => {
                assert!(
                    detail.contains("absolute"),
                    "the refusal names the absolute path: {detail}"
                );
            }
            other => panic!("expected ZipEntryUnsafe, got {other:?}"),
        }
    }

    /// HM-123 A2, the symlink-escape half: a symlink record (the mode's
    /// file-type bits) whose payload target is absolute or climbs out
    /// refuses; an in-tree target passes.
    #[test]
    fn a2_the_reader_refuses_escaping_symlink_targets() {
        for (label, target, escapes) in [
            ("abs", "/etc/passwd", true),
            ("rel", "../../etc/passwd", true),
            ("ok", "sibling.tbd", false),
        ] {
            let path = scratch_path(label);
            let bytes = render_zip(&[ZipEntry {
                name: "Payload/MyApp.app/latest".to_owned(),
                data: target.as_bytes().to_vec(),
                mode: 0o120_777,
            }]);
            std::fs::write(&path, &bytes).expect("the container writes");
            let outcome = super::read_zip(Path::new(&path));
            std::fs::remove_file(&path).expect("the scratch container cleans up");
            if escapes {
                let error = outcome.expect_err("the escape refuses");
                assert!(
                    matches!(error, DistError::ZipEntryUnsafe { .. }),
                    "the escaping link is an unsafe-entry refusal: {error:?}"
                );
            } else {
                let records = outcome.expect("the in-tree link reads back");
                assert_eq!(records.len(), 1, "the link record lands");
            }
        }
    }

    #[test]
    fn the_crc32_matches_the_reference_vectors() {
        // The published check vectors: "" and "123456789".
        assert_eq!(crc32(b""), 0);
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn the_container_headers_carry_the_fixed_fields() {
        let entries = vec![super::ZipEntry {
            name: "bin/run".to_owned(),
            data: b"carrot\n".to_vec(),
            mode: 0o100_755,
        }];
        let bytes = render_zip(&entries);
        // The local header's fixed fields (the ZIP local layout: sig,
        // version needed, flags, method, time, date).
        assert_eq!(
            u16::from_le_bytes(bytes[8..10].try_into().expect("method")),
            0,
            "the store method"
        );
        assert_eq!(
            u16::from_le_bytes(bytes[10..12].try_into().expect("time")),
            DOS_TIME
        );
        assert_eq!(
            u16::from_le_bytes(bytes[12..14].try_into().expect("date")),
            DOS_DATE
        );
        // The central directory's version fields, the external
        // attributes and the EOCD count.
        let cd_at = 30 + entries[0].name.len() + entries[0].data.len();
        assert_eq!(
            u16::from_le_bytes(bytes[cd_at + 4..cd_at + 6].try_into().expect("made by")),
            VERSION_MADE_BY
        );
        assert_eq!(
            u16::from_le_bytes(bytes[cd_at + 6..cd_at + 8].try_into().expect("needed")),
            VERSION_NEEDED
        );
        let attrs = u32::from_le_bytes(bytes[cd_at + 38..cd_at + 42].try_into().expect("attrs"));
        assert_eq!(attrs >> 0x10, 0o100_755, "the mode rides the attributes");
    }
}
