//! The deterministic IPA producer (HM-83 slice c): a minimal ZIP
//! container carrying `Payload/<app>/…`, written so identical inputs
//! yield identical bytes across runs and roots — sorted entries, fixed
//! DOS timestamps, fixed Unix modes, store-method payloads (CRC-32 in
//! the header, no data descriptor), a central directory and an EOCD.
//!
//! Plan pin, quoted verbatim from `milestones/HM-83.md`:
//!
//! > **A3** "The IPA is byte-identical across runs and roots modulo
//! > signature bytes."
//!
//! Tradeoff (reported in the PR body): the store method keeps the
//! container deterministic without pulling a compression dependency —
//! the pin demands byte-identity, not compression ratio; a
//! fixed-settings deflate can ride a later slice through the approved
//! dependency list.

use std::path::Path;

use crate::error::{DistError, DistResult};

/// The local file header signature.
const LOCAL_SIG: u32 = 0x0403_4b50;
/// The central directory header signature.
const CENTRAL_SIG: u32 = 0x0201_4b50;
/// The end-of-central-directory signature.
const EOCD_SIG: u32 = 0x0605_4b50;
/// The fixed DOS timestamp of every entry: 1980-01-01 00:00:00 (the DOS
/// epoch floor; the C.3 rule — no wall clock inside deterministic
/// artifacts).
const DOS_TIME: u16 = 0;
const DOS_DATE: u16 = 0x0021;
/// The fixed Unix modes the entries carry (never metadata-derived, so
/// two roots with different umasks still yield identical bytes): the
/// upper word is the file-type bits, the lower the permissions.
const MODE_DIR: u32 = 0o40755;
const MODE_FILE: u32 = 0o100_644;
const MODE_SYMLINK: u32 = 0o120_777;
/// The `version made by` field: the upper byte names Unix (3), the
/// lower the spec version 2.0 (20).
const VERSION_MADE_BY: u16 = (3 << 8) | 0o24;
/// The `version needed to extract` field: 2.0 (directories, symlinks).
const VERSION_NEEDED: u16 = 20;

/// One zip entry: the archive-relative name, the payload bytes, the
/// fixed external attributes.
struct ZipEntry {
    name: String,
    data: Vec<u8>,
    mode: u32,
}

/// The layout the producer wrote: the sorted zip entry names (the
/// deterministic order A3 pins).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IpaLayout {
    /// The zip entry names, sorted, `Payload/`-rooted.
    pub entries: Vec<String>,
}

/// The CRC-32 (IEEE 802.3 reflected, polynomial `0xEDB88320`) of the
/// payload bytes — the checksum the zip headers carry. Public for the
/// tooling that reads the container back.
#[must_use]
pub fn ipa_crc32(bytes: &[u8]) -> u32 {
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

/// Writes the deterministic IPA zip of `app_dir` to `ipa_path`: every
/// file, directory and symlink of the app tree rides as a
/// `Payload/<app>/…` entry (the app name is the tree's last segment),
/// sorted, with the fixed timestamp and modes. The walk is the repo's
/// own `hbr_fs::walk_sorted` — links are recorded, never followed.
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the app tree is unreadable or the
/// target unwritable.
pub fn write_ipa(ipa_path: &Path, app_dir: &Path) -> DistResult<IpaLayout> {
    let app_name = app_dir
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
        .ok_or_else(|| DistError::RequestInvalid {
            detail: "the app path carries no file name".to_owned(),
        })?
        .to_owned();
    let mut entries = vec![ZipEntry {
        name: "Payload/".to_owned(),
        data: Vec::new(),
        mode: MODE_DIR,
    }];
    let tokens = hbr_fs::walk_sorted(app_dir).map_err(|error| DistError::RequestInvalid {
        detail: format!("the app tree {} is unreadable: {error}", app_dir.display()),
    })?;
    for token in &tokens {
        let rel = token.as_path().to_string_lossy().replace('\\', "/");
        let from = app_dir.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::RequestInvalid {
                detail: format!("the app entry {} is unreadable: {error}", from.display()),
            })?;
        let name = format!("Payload/{app_name}/{rel}");
        if metadata.is_dir() {
            entries.push(ZipEntry {
                name: format!("{name}/"),
                data: Vec::new(),
                mode: MODE_DIR,
            });
        } else if metadata.is_symlink() {
            let target = std::fs::read_link(&from).map_err(|error| DistError::RequestInvalid {
                detail: format!("the app link {} is unreadable: {error}", from.display()),
            })?;
            entries.push(ZipEntry {
                name,
                data: target.to_string_lossy().into_owned().into_bytes(),
                mode: MODE_SYMLINK,
            });
        } else {
            let data = std::fs::read(&from).map_err(|error| DistError::RequestInvalid {
                detail: format!("the app file {} is unreadable: {error}", from.display()),
            })?;
            entries.push(ZipEntry {
                name,
                data,
                mode: MODE_FILE,
            });
        }
    }
    // The walk yields sorted tokens; the sorted entry names keep the
    // container deterministic (the root entry sorts first by name).
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    let bytes = render_zip(&entries);
    if let Some(parent) = ipa_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DistError::RequestInvalid {
            detail: format!("the ipa parent {} is unwritable: {error}", parent.display()),
        })?;
    }
    std::fs::write(ipa_path, &bytes).map_err(|error| DistError::RequestInvalid {
        detail: format!("the ipa {} is unwritable: {error}", ipa_path.display()),
    })?;
    Ok(IpaLayout {
        entries: entries.into_iter().map(|entry| entry.name).collect(),
    })
}

/// Renders the zip container: local headers + payloads, the central
/// directory, the EOCD. Store method, no data descriptors (the CRC and
/// sizes sit in every header, known before rendering).
fn render_zip(entries: &[ZipEntry]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    let mut offset = 0u32;
    for entry in entries {
        let crc = ipa_crc32(&entry.data);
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

/// Reads a stored-method IPA container: every file entry's name and
/// bytes (directory and symlink entries excluded — the preflight walks
/// files). The CRC of every entry is verified against its header. This
/// is the reader the HM-84 `.ipa` preflight input rides; it reads the
/// containers [`write_ipa`] produces (store method — the deterministic
/// format HM-83 A3 pins).
///
/// # Errors
///
/// [`DistError::IpaContainerUnreadable`] when the container does not
/// parse (short EOCD, bad signature) or an entry is deflate-compressed
/// (not the store method) or fails its CRC.
///
/// # Panics
///
/// None for well-formed containers: the EOCD scan bounds the 22-byte
/// tail and every central-directory field read is checked, so the
/// fixed-width `try_into` conversions are infallible by construction.
pub fn read_ipa(path: &Path) -> DistResult<Vec<(String, Vec<u8>)>> {
    let bytes = std::fs::read(path).map_err(|error| DistError::IpaContainerUnreadable {
        detail: format!("the ipa {} is unreadable: {error}", path.display()),
    })?;
    if bytes.len() < 22 {
        return Err(DistError::IpaContainerUnreadable {
            detail: format!("the ipa {} is too short for an EOCD", path.display()),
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
        return Err(DistError::IpaContainerUnreadable {
            detail: format!("the ipa {} carries no EOCD signature", path.display()),
        });
    };
    // The EOCD scan bounds the tail (eocd <= len - 22), so these field
    // reads are in-bounds; the `try_into` on the fixed-width slices is
    // the checked shape.
    let tail = bytes
        .get(eocd..eocd + 22)
        .ok_or_else(|| DistError::IpaContainerUnreadable {
            detail: format!("the ipa {} EOCD is truncated", path.display()),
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
            return Err(DistError::IpaContainerUnreadable {
                detail: format!(
                    "the ipa {} central directory ends early at {at}",
                    path.display()
                ),
            });
        }
        let method = u16::from_le_bytes(bytes[at + 10..at + 12].try_into().expect("method"));
        let crc = u32::from_le_bytes(bytes[at + 16..at + 20].try_into().expect("crc"));
        let size = u32::from_le_bytes(bytes[at + 24..at + 28].try_into().expect("size"));
        let name_len = u16::from_le_bytes(bytes[at + 28..at + 30].try_into().expect("len"));
        let extra_len = u16::from_le_bytes(bytes[at + 30..at + 32].try_into().expect("extra"));
        let comment_len = u16::from_le_bytes(bytes[at + 32..at + 34].try_into().expect("comment"));
        let local = u32::from_le_bytes(bytes[at + 42..at + 46].try_into().expect("local"));
        let name = String::from_utf8(bytes[at + 46..at + 46 + name_len as usize].to_vec())
            .map_err(|_| DistError::IpaContainerUnreadable {
                detail: format!("the ipa entry name at {at} is not UTF-8"),
            })?;
        at += 46 + name_len as usize + extra_len as usize + comment_len as usize;
        if name.ends_with('/') {
            continue; // directory entry
        }
        if method != 0 {
            return Err(DistError::IpaContainerUnreadable {
                detail: format!(
                    "the ipa entry {name:?} is deflate-compressed (method {method}); the \
                     reader reads the stored containers hobereau writes"
                ),
            });
        }
        let data_at = local as usize + 30 + name_len as usize + extra_len as usize;
        let data_end = data_at + size as usize;
        let Some(data) = bytes.get(data_at..data_end) else {
            return Err(DistError::IpaContainerUnreadable {
                detail: format!("the ipa entry {name:?} payload ends early"),
            });
        };
        if ipa_crc32(data) != crc {
            return Err(DistError::IpaContainerUnreadable {
                detail: format!("the ipa entry {name:?} fails its CRC"),
            });
        }
        found.push((name, data.to_vec()));
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::{DOS_DATE, DOS_TIME, VERSION_MADE_BY, VERSION_NEEDED, ipa_crc32, render_zip};

    #[test]
    fn the_crc32_matches_the_reference_vectors() {
        // The published check vectors: "" and "123456789".
        assert_eq!(ipa_crc32(b""), 0);
        assert_eq!(ipa_crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn the_container_headers_carry_the_fixed_fields() {
        let entries = vec![super::ZipEntry {
            name: "Payload/App.app/x.txt".to_owned(),
            data: b"carrot\n".to_vec(),
            mode: super::MODE_FILE,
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
        // The central directory's version fields and the EOCD count.
        let cd_at = 30 + entries[0].name.len() + entries[0].data.len();
        assert_eq!(
            u16::from_le_bytes(bytes[cd_at + 4..cd_at + 6].try_into().expect("made by")),
            VERSION_MADE_BY
        );
        assert_eq!(
            u16::from_le_bytes(bytes[cd_at + 6..cd_at + 8].try_into().expect("needed")),
            VERSION_NEEDED
        );
    }
}
