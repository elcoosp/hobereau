//! The sdk import pipeline (HM-101 A1: "sdk import from a fixture archive
//! extracts into a fingerprinted directory and no export command exists").
//! The archive's own content digest names the destination directory: the
//! same archive imports exactly once, a re-import is a no-op that returns
//! the recorded report, and no surface exports, downloads or redistributes
//! SDK content (the FENCE line and ADR-0031).

use std::io::Write;
use std::path::{Path, PathBuf};

use hbr_fs::Digest;

use crate::cpio::{CpioEntry, CpioKind, CpioReader};
use crate::error::{SdkError, SdkResult};
use crate::pbzx;
use crate::xar::XarArchive;

/// The schema tag the marker file and the CLI document carry.
pub const IMPORT_SCHEMA: &str = "sdk-import-v1";
/// The marker file name inside the fingerprinted directory.
const MARKER: &str = "hobereau-sdk-import.json";

/// The report one import produces (and a re-import re-records verbatim
/// with `reused: true`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    /// The archive's content digest, lowercase hex (the destination name).
    pub archive_digest: String,
    /// The archive file's size in bytes.
    pub archive_bytes: u64,
    /// The digest payload bytes that decoded out of the pbzx stream.
    pub payload_bytes: u64,
    /// The directory NAME inside the cache root (`sdk-import-v1` layout:
    /// the digest hex), not an absolute path — the marker stays portable.
    pub destination: String,
    /// Regular files extracted.
    pub files: u64,
    /// Directories extracted.
    pub directories: u64,
    /// Symbolic links extracted.
    pub symlinks: u64,
    /// Bytes written into the tree (files plus symlink targets).
    pub extracted_bytes: u64,
    /// Top-level entry names the tree carries (the SDK root names).
    pub top_level: Vec<String>,
    /// Non-file entries recorded but not written (devices, fifos).
    pub skipped: Vec<String>,
    /// True when the fingerprinted directory already existed and the
    /// recorded report was returned without re-extracting.
    pub reused: bool,
}

impl ImportReport {
    /// The schema-versioned JSON document the CLI prints and the marker
    /// file stores.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": IMPORT_SCHEMA,
            "archive_digest": self.archive_digest,
            "archive_bytes": self.archive_bytes,
            "payload_bytes": self.payload_bytes,
            "destination": self.destination,
            "files": self.files,
            "directories": self.directories,
            "symlinks": self.symlinks,
            "extracted_bytes": self.extracted_bytes,
            "top_level": self.top_level,
            "skipped": self.skipped,
            "reused": self.reused,
        })
    }
}

/// Imports `archive` (an `Xcode.xip` or SDK archive) into the
/// content-fingerprinted directory under `cache_root`.
///
/// The pipeline: hash the archive bytes → if the digest directory exists
/// with its marker, return the recorded report (`reused: true`) → else
/// open the xar container, stream its `payload` entry through the pbzx
/// decoder into a staging tree, walk the cpio entries into that tree,
/// write the marker last, and rename the staging directory into place —
/// so a failure anywhere leaves no partial SDK behind.
///
/// # Errors
///
/// The typed refusals of [`SdkError`]: not an xar container, no payload
/// entry, an unknown payload encoding, a corrupt payload, a malformed
/// cpio tree, an unsafe entry path, or an I/O failure — every refusal
/// names its registry code, none leaves a partial tree.
pub fn import_archive(archive: &Path, cache_root: &Path) -> SdkResult<ImportReport> {
    let digest = Digest::of_file(archive).map_err(|error| SdkError::ImportRefused {
        detail: format!(
            "the archive is unreadable: {}",
            error.diagnostic().message()
        ),
    })?;
    let archive_bytes = std::fs::metadata(archive)
        .map_err(|error| SdkError::ImportRefused {
            detail: format!("the archive is unreadable: {error}"),
        })?
        .len();
    let archive_digest = digest.to_hex();
    let destination = cache_root.join(&archive_digest);
    let marker_path = destination.join(MARKER);
    if marker_path.is_file() {
        let marker = std::fs::read(&marker_path).map_err(|error| SdkError::ExtractFailed {
            detail: format!("the import marker is unreadable: {error}"),
        })?;
        let mut value: serde_json::Value =
            serde_json::from_slice(&marker).map_err(|error| SdkError::ExtractFailed {
                detail: format!("the import marker is malformed: {error}"),
            })?;
        if value.get("schema").and_then(serde_json::Value::as_str) != Some(IMPORT_SCHEMA) {
            return Err(SdkError::ExtractFailed {
                detail: "the import marker carries a foreign schema".to_owned(),
            });
        }
        value["reused"] = serde_json::Value::Bool(true);
        return report_from_marker(&value);
    }
    if destination.exists() {
        return Err(SdkError::ImportRefused {
            detail: format!(
                "the fingerprinted directory {archive_digest} exists without an import \
                 marker; refusing to touch foreign content"
            ),
        });
    }
    let staging = cache_root.join(format!(".staging-{archive_digest}"));
    let _ = std::fs::remove_dir_all(&staging);
    std::fs::create_dir_all(&staging).map_err(|error| SdkError::ExtractFailed {
        detail: format!("the staging directory could not be created: {error}"),
    })?;
    let report =
        extract_into(archive, &staging, &archive_digest, archive_bytes).and_then(|report| {
            finalize_import(&staging, &destination, &report)?;
            Ok(report)
        });
    match report {
        Ok(report) => Ok(report),
        Err(error) => {
            let _ = std::fs::remove_dir_all(&staging);
            Err(error)
        }
    }
}

/// Writes the import marker into the staging tree and moves the tree into
/// its fingerprinted destination. The marker records the fresh-import
/// verdict; the reuse path flips it on read.
fn finalize_import(staging: &Path, destination: &Path, report: &ImportReport) -> SdkResult<()> {
    let marker_json = report.to_json();
    let mut marker_file =
        std::fs::File::create(staging.join(MARKER)).map_err(|error| SdkError::ExtractFailed {
            detail: format!("the import marker could not be written: {error}"),
        })?;
    serde_json::to_writer_pretty(&mut marker_file, &marker_json).map_err(|error| {
        SdkError::ExtractFailed {
            detail: format!("the import marker could not be written: {error}"),
        }
    })?;
    marker_file
        .flush()
        .map_err(|error| SdkError::ExtractFailed {
            detail: format!("the import marker could not be written: {error}"),
        })?;
    std::fs::rename(staging, destination).map_err(|error| SdkError::ExtractFailed {
        detail: format!("the staging tree could not be moved into place: {error}"),
    })
}

/// Rebuilds the report from a marker document (the reuse path).
fn report_from_marker(value: &serde_json::Value) -> SdkResult<ImportReport> {
    let field = |name: &str| -> SdkResult<serde_json::Value> {
        value
            .get(name)
            .cloned()
            .ok_or_else(|| SdkError::ExtractFailed {
                detail: format!("the import marker misses the {name} field"),
            })
    };
    let string_list = |name: &str| -> SdkResult<Vec<String>> {
        serde_json::from_value(field(name)?).map_err(|error| SdkError::ExtractFailed {
            detail: format!("the import marker's {name} field is malformed: {error}"),
        })
    };
    let number = |name: &str| -> SdkResult<u64> {
        serde_json::from_value(field(name)?).map_err(|error| SdkError::ExtractFailed {
            detail: format!("the import marker's {name} field is malformed: {error}"),
        })
    };
    Ok(ImportReport {
        archive_digest: serde_json::from_value(field("archive_digest")?).map_err(|error| {
            SdkError::ExtractFailed {
                detail: format!("the import marker's archive_digest is malformed: {error}"),
            }
        })?,
        archive_bytes: number("archive_bytes")?,
        payload_bytes: number("payload_bytes")?,
        destination: serde_json::from_value(field("destination")?).map_err(|error| {
            SdkError::ExtractFailed {
                detail: format!("the import marker's destination is malformed: {error}"),
            }
        })?,
        files: number("files")?,
        directories: number("directories")?,
        symlinks: number("symlinks")?,
        extracted_bytes: number("extracted_bytes")?,
        top_level: string_list("top_level")?,
        skipped: string_list("skipped")?,
        reused: serde_json::from_value(field("reused")?).unwrap_or(true),
    })
}

/// The extraction half: xar → pbzx → cpio into `staging`. The decoded
/// payload is a scratch file inside the staging tree, removed before the
/// tree is renamed into place, so the fingerprinted directory holds only
/// the SDK tree and the marker.
fn extract_into(
    archive: &Path,
    staging: &Path,
    archive_digest: &str,
    archive_bytes: u64,
) -> SdkResult<ImportReport> {
    let xar = XarArchive::open(archive)?;
    let payload = xar.payload_entry()?.clone();
    // The TOC may store the payload under a named encoding; Apple's XIP
    // packaging stores it raw (the pbzx stream itself is the compression).
    // A compression encoding attribute means this is not the payload
    // grammar the importer decodes.
    if let Some(encoding) = unsupported_payload_encoding(&payload) {
        return Err(SdkError::PayloadEncodingUnknown { encoding });
    }
    let payload_file = staging.join("payload.cpio");
    let payload_bytes = {
        let reader = xar.entry_reader(&payload)?;
        let mut sink =
            std::fs::File::create(&payload_file).map_err(|error| SdkError::ExtractFailed {
                detail: format!("the decoded payload file could not be created: {error}"),
            })?;
        let payload_bytes = pbzx::decode(&mut { reader }, &mut sink)?;
        sink.flush().map_err(|error| SdkError::ExtractFailed {
            detail: format!("the decoded payload could not be written: {error}"),
        })?;
        payload_bytes
    };
    let mut report = ImportReport {
        archive_digest: archive_digest.to_owned(),
        archive_bytes,
        payload_bytes,
        destination: archive_digest.to_owned(),
        files: 0,
        directories: 0,
        symlinks: 0,
        extracted_bytes: 0,
        top_level: Vec::new(),
        skipped: Vec::new(),
        reused: false,
    };
    {
        let payload =
            std::fs::File::open(&payload_file).map_err(|error| SdkError::ExtractFailed {
                detail: format!("the decoded payload could not be reopened: {error}"),
            })?;
        let mut reader = CpioReader::new(std::io::BufReader::new(payload));
        while let Some(entry) = reader.next_entry()? {
            write_entry(staging, &entry, &mut report)?;
        }
    }
    std::fs::remove_file(&payload_file).map_err(|error| SdkError::ExtractFailed {
        detail: format!("the scratch payload file could not be removed: {error}"),
    })?;
    Ok(report)
}

/// The payload entry's compression encoding when the TOC names one the
/// importer does not decode: the raw pbzx stream is the only payload
/// grammar (a gzip/bzip2/base64 wrapper is a different archive shape).
/// The `<data><encoding style="...">` attribute is the real xar spelling;
/// the checksum-style scan keeps the fixture grammar's synthetic
/// spelling covered.
fn unsupported_payload_encoding(entry: &crate::xar::XarEntry) -> Option<String> {
    const UNSUPPORTED: [&str; 3] = [
        "application/x-gzip",
        "application/x-bzip2",
        "application/octet-stream+base64",
    ];
    entry
        .encoding
        .as_deref()
        .filter(|encoding| UNSUPPORTED.contains(encoding))
        .map(str::to_owned)
        .or_else(|| {
            entry
                .checksums
                .iter()
                .map(|(style, _)| style)
                .find(|style| UNSUPPORTED.contains(&style.as_str()))
                .cloned()
        })
}

/// Normalizes one cpio entry path into the relative path under the
/// staging tree, and returns the tree's top-level component alongside it.
/// The packager's leading `./` and empty components are dropped; an
/// absolute path or any `..` component is refused as the zip-slip shape,
/// and a path that names no entry at all (`./`, `.`) is refused too.
fn normalize_entry_path(entry_path: &str) -> SdkResult<(PathBuf, String)> {
    let normalized = entry_path.strip_prefix("./").unwrap_or(entry_path);
    if normalized.starts_with('/') {
        return Err(SdkError::ImportRefused {
            detail: format!("the archive carries an absolute entry path: {entry_path}"),
        });
    }
    let mut relative = PathBuf::new();
    let mut root: Option<String> = None;
    for component in normalized.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                return Err(SdkError::ImportRefused {
                    detail: format!(
                        "the archive carries a parent-directory entry path: {entry_path}"
                    ),
                });
            }
            part => {
                if root.is_none() {
                    root = Some(part.to_owned());
                }
                relative.push(part);
            }
        }
    }
    let Some(root) = root else {
        return Err(SdkError::ImportRefused {
            detail: format!("the archive carries an empty entry path: {entry_path}"),
        });
    };
    Ok((relative, root))
}

/// Writes one cpio entry into the staging tree, refusing paths that would
/// escape it (the zip-slip refusal: an absolute path or a `..` component
/// is not SDK content, it is an attack shape). The symlink lane validates
/// the link's target the same way (HM-123 A2: a link pointing outside the
/// tree is the symlink-escape shape), and every write refuses a symlinked
/// ancestor so a hostile link can never redirect a later entry's bytes.
fn write_entry(staging: &Path, entry: &CpioEntry, report: &mut ImportReport) -> SdkResult<()> {
    let (relative, root) = normalize_entry_path(&entry.path)?;
    if !report.top_level.iter().any(|name| name == &root) {
        report.top_level.push(root);
    }
    let target = staging.join(&relative);
    match entry.kind() {
        CpioKind::Directory => {
            ensure_no_symlink_ancestors(staging, &relative)?;
            std::fs::create_dir_all(&target).map_err(|error| SdkError::ExtractFailed {
                detail: format!("the directory {} could not be created: {error}", entry.path),
            })?;
            apply_permissions(&target, entry.mode)?;
            report.directories += 1;
        }
        CpioKind::File => {
            ensure_no_symlink_ancestors(staging, &relative)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| SdkError::ExtractFailed {
                    detail: format!("the parent of {} could not be created: {error}", entry.path),
                })?;
            }
            let mut file =
                std::fs::File::create(&target).map_err(|error| SdkError::ExtractFailed {
                    detail: format!("the file {} could not be created: {error}", entry.path),
                })?;
            file.write_all(&entry.data)
                .map_err(|error| SdkError::ExtractFailed {
                    detail: format!("the file {} could not be written: {error}", entry.path),
                })?;
            apply_permissions(&target, entry.mode)?;
            report.files += 1;
            report.extracted_bytes += entry.data.len() as u64;
        }
        CpioKind::Symlink => {
            let target_path = std::str::from_utf8(&entry.data)
                .map_err(|error| SdkError::CpioMalformed {
                    detail: format!("the symlink {} target is not UTF-8: {error}", entry.path),
                })?
                .to_owned();
            validate_symlink_target(&entry.path, &target_path)?;
            ensure_no_symlink_ancestors(staging, &relative)?;
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|error| SdkError::ExtractFailed {
                    detail: format!("the parent of {} could not be created: {error}", entry.path),
                })?;
            }
            #[cfg(unix)]
            {
                std::os::unix::fs::symlink(&target_path, &target).map_err(|error| {
                    SdkError::ExtractFailed {
                        detail: format!("the symlink {} could not be created: {error}", entry.path),
                    }
                })?;
            }
            #[cfg(not(unix))]
            {
                let _ = &target_path;
                return Err(SdkError::ExtractFailed {
                    detail: format!(
                        "the symlink {} needs a POSIX filesystem; the host is not one",
                        entry.path
                    ),
                });
            }
            report.symlinks += 1;
            report.extracted_bytes += target_path.len() as u64;
        }
        CpioKind::Other => {
            report.skipped.push(entry.path.clone());
        }
    }
    Ok(())
}

/// The HM-123 A2 symlink-target check: a link whose target is absolute
/// or carries `..` components would resolve outside (or climb out of)
/// the extraction tree — the escape shape, refused before the link is
/// created. An in-tree sibling target (the SDK tree's
/// `libinternal.dylib -> libSystem.tbd` shape) passes.
fn validate_symlink_target(entry_path: &str, target: &str) -> SdkResult<()> {
    if target.is_empty() {
        return Err(SdkError::ImportRefused {
            detail: format!("the symlink {entry_path} carries an empty target"),
        });
    }
    if target.starts_with('/') {
        return Err(SdkError::ImportRefused {
            detail: format!(
                "the archive carries a symlink escape: {entry_path} targets the absolute \
                 path {target}"
            ),
        });
    }
    if target.split('/').any(|component| component == "..") {
        return Err(SdkError::ImportRefused {
            detail: format!(
                "the archive carries a symlink escape: {entry_path} targets {target}, which \
                 climbs out of the extraction tree"
            ),
        });
    }
    Ok(())
}

/// The HM-123 A2 write-through check: every ancestor directory the entry
/// lands under must not be an existing symlink — a link placed earlier in
/// the same archive could redirect this entry's bytes outside the tree.
/// The walk is over `staging`-relative components and never follows a
/// link (the check reads link metadata, not targets). A MISSING ancestor
/// is not the escape shape: the writers below create it as a real
/// directory (`create_dir_all`), so `NotFound` passes and only a real
/// inspection failure refuses.
fn ensure_no_symlink_ancestors(staging: &Path, relative: &Path) -> SdkResult<()> {
    let mut cursor = staging.to_path_buf();
    let components: Vec<_> = relative.components().collect();
    for (index, component) in components.iter().enumerate() {
        cursor.push(component);
        // The final component is the entry itself (a link entry is
        // legitimately a link); only the ancestors matter.
        if index + 1 == components.len() {
            break;
        }
        let metadata = match std::fs::symlink_metadata(&cursor) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => {
                return Err(SdkError::ExtractFailed {
                    detail: format!(
                        "the ancestor {} of {} could not be inspected: {error}",
                        cursor.display(),
                        relative.display()
                    ),
                });
            }
        };
        if metadata.file_type().is_symlink() {
            return Err(SdkError::ImportRefused {
                detail: format!(
                    "the archive writes through a symlink escape: {} is a symlinked \
                     ancestor of {}",
                    cursor.display(),
                    relative.display()
                ),
            });
        }
    }
    Ok(())
}

/// Applies the entry's permission bits (Unix only; a no-op elsewhere).
fn apply_permissions(path: &Path, mode: u32) -> SdkResult<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode & 0o777)).map_err(
            |error| SdkError::ExtractFailed {
                detail: format!(
                    "the permissions of {} could not be set: {error}",
                    path.display()
                ),
            },
        )?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_entry_path_drops_the_dot_prefix_and_empty_components() {
        let (relative, root) =
            normalize_entry_path("./iPhoneOS.sdk/usr//lib/libSystem.tbd").expect("valid");
        assert_eq!(
            relative,
            PathBuf::from("iPhoneOS.sdk/usr/lib/libSystem.tbd")
        );
        assert_eq!(root, "iPhoneOS.sdk");

        let (relative, root) = normalize_entry_path("iPhoneOS.sdk").expect("valid");
        assert_eq!(relative, PathBuf::from("iPhoneOS.sdk"));
        assert_eq!(root, "iPhoneOS.sdk");

        let (relative, root) = normalize_entry_path("./a/./b").expect("valid");
        assert_eq!(relative, PathBuf::from("a/b"));
        assert_eq!(root, "a");
    }

    #[test]
    fn normalize_entry_path_refuses_absolute_parent_and_empty_paths() {
        for hostile in ["/etc/passwd", "./../escape", "a/../b", ".."] {
            let error = normalize_entry_path(hostile).expect_err("the hostile path refuses");
            assert!(
                matches!(error, SdkError::ImportRefused { .. }),
                "{hostile} is an import refusal: {error:?}"
            );
        }
        for empty in ["./", ".", ""] {
            let error = normalize_entry_path(empty).expect_err("the empty path refuses");
            assert!(
                matches!(error, SdkError::ImportRefused { .. }),
                "{empty:?} is an import refusal: {error:?}"
            );
        }
    }

    #[test]
    fn validate_symlink_target_accepts_in_tree_and_refuses_escapes() {
        assert!(validate_symlink_target("x", "libSystem.tbd").is_ok());
        assert!(validate_symlink_target("x", "usr/lib/libSystem.tbd").is_ok());
        for hostile in ["", "/etc/passwd", "..", "a/../../b", "../x"] {
            let error = validate_symlink_target("x", hostile).expect_err("the escape refuses");
            assert!(
                matches!(error, SdkError::ImportRefused { .. }),
                "{hostile:?} is an import refusal: {error:?}"
            );
        }
    }

    #[test]
    fn unsupported_payload_encoding_reads_the_encoding_attribute() {
        let entry = crate::xar::XarEntry {
            name: "payload".to_owned(),
            kind: "file".to_owned(),
            offset: 0,
            length: 0,
            size: 0,
            checksums: Vec::new(),
            extracted_checksums: Vec::new(),
            encoding: Some("application/x-gzip".to_owned()),
        };
        assert_eq!(
            unsupported_payload_encoding(&entry).as_deref(),
            Some("application/x-gzip")
        );
        let stored = crate::xar::XarEntry {
            encoding: Some("application/octet-stream".to_owned()),
            ..entry.clone()
        };
        assert_eq!(unsupported_payload_encoding(&stored), None);
        let fixture_style = crate::xar::XarEntry {
            encoding: None,
            checksums: vec![("application/x-bzip2".to_owned(), String::new())],
            ..entry
        };
        assert_eq!(
            unsupported_payload_encoding(&fixture_style).as_deref(),
            Some("application/x-bzip2")
        );
    }

    #[test]
    fn the_report_json_carries_the_schema_and_fields() {
        let report = ImportReport {
            archive_digest: "ab".to_owned(),
            archive_bytes: 10,
            payload_bytes: 4,
            destination: "ab".to_owned(),
            files: 1,
            directories: 1,
            symlinks: 0,
            extracted_bytes: 3,
            top_level: vec!["SDK".to_owned()],
            skipped: Vec::new(),
            reused: false,
        };
        let json = report.to_json();
        assert_eq!(json["schema"], IMPORT_SCHEMA);
        assert_eq!(json["reused"], false);
        assert_eq!(json["top_level"][0], "SDK");
    }
}
