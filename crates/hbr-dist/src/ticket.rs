//! The stapled-ticket location reader (HM-85 A4, the ticket-location
//! spike): `xcrun stapler staple` embeds the notarization ticket at the
//! documented bundle location — a regular file at
//! [`BUNDLE_TICKET_LOCATION`], `Contents/CodeResources` (not the
//! resource seal at `Contents/_CodeSignature/CodeResources`) — in a
//! signed container the spike recorded against real stapler output
//! (ADR-0033): the `s8ch` magic, version `1`, the CMS payload length,
//! the record length, the DER CMS `SignedData` payload and the trailing
//! `g8tk` record that carries the stapled code-directory hash.
//!
//! The reader checks presence and container shape at the documented
//! location and fails closed on a missing, malformed or symlink-escaping
//! ticket. It does not cryptographically validate the ticket:
//! `xcrun stapler validate` (the [`crate::staple::StaplerDelegate`]
//! validate verb) remains the oracle for that half of the pin.
//!
//! Plan pin, quoted verbatim from `milestones/HM-85.md`:
//!
//! > **A4** "A stapled bundle contains the ticket at the documented
//! > location and stapler validate accepts it (T3/T4)."

use std::path::{Path, PathBuf};

use crate::error::{DistError, DistResult};

/// The documented bundle-relative location of the stapled notarization
/// ticket (the spike-verified location: `Contents/CodeResources`).
pub const BUNDLE_TICKET_LOCATION: &str = "Contents/CodeResources";

/// The recorded ticket container magic (the first four bytes of a
/// stapled ticket file).
pub const TICKET_CONTAINER_MAGIC: [u8; 4] = *b"s8ch";

/// The recorded ticket container version (the little-endian `u32` after
/// the magic).
pub const TICKET_CONTAINER_VERSION: u32 = 1;

/// The recorded trailing record magic (after the CMS payload).
pub const TICKET_RECORD_MAGIC: [u8; 4] = *b"g8tk";

/// The size of the recorded container header: magic, version, CMS
/// payload length, record length.
const HEADER_LEN: usize = 16;

/// The recorded ticket container header: the four little-endian fields
/// the real stapler output carries before the CMS payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TicketHeader {
    /// The container version (observed `1`).
    pub version: u32,
    /// The CMS `SignedData` payload length in bytes.
    pub cms_len: u32,
    /// The trailing record length in bytes.
    pub record_len: u32,
}

/// A ticket read back from a bundle's documented location.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StapledTicket {
    /// The ticket file the reader resolved (`<bundle>/Contents/CodeResources`).
    pub location: PathBuf,
    /// The recorded container header.
    pub header: TicketHeader,
    /// The ticket file's size in bytes.
    pub size: u64,
}

impl StapledTicket {
    /// A fixed summary of the ticket: the documented location plus the
    /// recorded header fields (never the absolute bundle path, so the
    /// summary is stable across roots).
    #[must_use]
    pub fn summary(&self) -> String {
        format!(
            "{BUNDLE_TICKET_LOCATION}: s8ch v{} (cms {} bytes, record {} bytes, {} bytes total)",
            self.header.version, self.header.cms_len, self.header.record_len, self.size
        )
    }
}

/// The path of the ticket at the documented location inside `bundle`.
#[must_use]
pub fn ticket_path(bundle: &Path) -> PathBuf {
    bundle.join(BUNDLE_TICKET_LOCATION)
}

/// Parses the recorded ticket container header out of `bytes`, refusing
/// anything outside the shape the spike recorded: short or bad-magic
/// headers, a version other than [`TICKET_CONTAINER_VERSION`], a CMS
/// payload that overruns the container or does not start with a DER
/// SEQUENCE, and a missing or overrunning trailing record.
///
/// # Errors
///
/// [`DistError::TicketUnreadable`] when the container is not the
/// recorded shape.
pub fn parse_ticket_container(bytes: &[u8]) -> DistResult<TicketHeader> {
    if bytes.len() < HEADER_LEN {
        return Err(unreadable(format!(
            "the ticket container is {} bytes, shorter than its {HEADER_LEN}-byte header",
            bytes.len()
        )));
    }
    if bytes[..4] != TICKET_CONTAINER_MAGIC {
        return Err(unreadable(format!(
            "the ticket container does not start with the recorded s8ch magic (got {:?})",
            String::from_utf8_lossy(&bytes[..4])
        )));
    }
    let version = read_u32(bytes, 4);
    if version != TICKET_CONTAINER_VERSION {
        return Err(unreadable(format!(
            "the ticket container version {version} is not the recorded version {TICKET_CONTAINER_VERSION}"
        )));
    }
    let cms_len = read_u32(bytes, 8);
    let record_len = read_u32(bytes, 12);
    if cms_len == 0 {
        return Err(unreadable(
            "the ticket container declares an empty CMS payload",
        ));
    }
    let cms_end = HEADER_LEN
        .checked_add(cms_len as usize)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| {
            unreadable(format!(
                "the ticket CMS payload ({cms_len} bytes) overruns the {}-byte container",
                bytes.len()
            ))
        })?;
    if bytes[HEADER_LEN] != 0x30 {
        return Err(unreadable(
            "the ticket CMS payload does not start with a DER SEQUENCE tag",
        ));
    }
    let record_magic_end = cms_end
        .checked_add(TICKET_RECORD_MAGIC.len())
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| {
            unreadable("the ticket container ends before the trailing g8tk record")
        })?;
    if bytes[cms_end..record_magic_end] != TICKET_RECORD_MAGIC {
        return Err(unreadable(
            "the ticket container does not carry the recorded g8tk record after the CMS payload",
        ));
    }
    if record_len == 0 {
        return Err(unreadable(
            "the ticket container declares an empty record",
        ));
    }
    cms_end
        .checked_add(record_len as usize)
        .filter(|end| *end <= bytes.len())
        .ok_or_else(|| {
            unreadable(format!(
                "the ticket record ({record_len} bytes) overruns the {}-byte container",
                bytes.len()
            ))
        })?;
    Ok(TicketHeader {
        version,
        cms_len,
        record_len,
    })
}

/// Reads the stapled notarization ticket at the documented location
/// inside `bundle` (`Contents/CodeResources`).
///
/// The read fails closed: a missing ticket, a ticket path that is not a
/// regular file, a symlinked ticket or `Contents` directory that would
/// resolve outside the bundle, and a container outside the recorded
/// `s8ch` shape are all refused with [`DistError::TicketUnreadable`].
/// The ticket's cryptographic validity is `xcrun stapler validate`'s
/// verdict, not this reader's.
///
/// # Errors
///
/// [`DistError::TicketUnreadable`] when the documented location is
/// missing, escapes the bundle by symlink, cannot be read or does not
/// carry the recorded container shape.
pub fn read_stapled_ticket(bundle: &Path) -> DistResult<StapledTicket> {
    let contents = bundle.join("Contents");
    if let Ok(meta) = std::fs::symlink_metadata(&contents)
        && meta.file_type().is_symlink()
    {
        return Err(unreadable(
            "the bundle's Contents directory is a symbolic link; refusing to read a ticket \
             that resolves outside the bundle",
        ));
    }
    let path = ticket_path(bundle);
    let meta = std::fs::symlink_metadata(&path).map_err(|error| {
        unreadable(format!(
            "no ticket at the documented location {BUNDLE_TICKET_LOCATION}: {error}"
        ))
    })?;
    if meta.file_type().is_symlink() {
        return Err(unreadable(format!(
            "the ticket at {BUNDLE_TICKET_LOCATION} is a symbolic link; refusing to read a ticket \
             that resolves outside the bundle"
        )));
    }
    if !meta.is_file() {
        return Err(unreadable(format!(
            "the entry at {BUNDLE_TICKET_LOCATION} is not a regular file"
        )));
    }
    let bytes = std::fs::read(&path).map_err(|error| {
        unreadable(format!(
            "the ticket at {BUNDLE_TICKET_LOCATION} cannot be read: {error}"
        ))
    })?;
    let header = parse_ticket_container(&bytes)?;
    Ok(StapledTicket {
        location: path,
        header,
        size: bytes.len() as u64,
    })
}

/// The shared refusal constructor.
fn unreadable(detail: impl Into<String>) -> DistError {
    DistError::TicketUnreadable {
        detail: detail.into(),
    }
}

/// Reads a little-endian `u32` at `offset` (the callers check the
/// header length first).
fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

#[cfg(test)]
mod tests {
    use super::{
        BUNDLE_TICKET_LOCATION, TICKET_CONTAINER_MAGIC, TICKET_CONTAINER_VERSION, ticket_path,
        parse_ticket_container,
    };
    use crate::error::DistError;
    use std::path::Path;

    /// A valid synthetic container in the recorded layout.
    fn container(cms_len: u32, record_len: u32, record_magic: [u8; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&TICKET_CONTAINER_MAGIC);
        bytes.extend_from_slice(&TICKET_CONTAINER_VERSION.to_le_bytes());
        bytes.extend_from_slice(&cms_len.to_le_bytes());
        bytes.extend_from_slice(&record_len.to_le_bytes());
        let mut cms = vec![0u8; cms_len as usize];
        if !cms.is_empty() {
            cms[0] = 0x30;
        }
        bytes.extend_from_slice(&cms);
        let mut record = vec![0u8; record_len as usize];
        if record.len() >= 4 {
            record[..4].copy_from_slice(&record_magic);
        }
        bytes.extend_from_slice(&record);
        bytes
    }

    fn is_unreadable(bytes: &[u8]) -> bool {
        matches!(
            parse_ticket_container(bytes),
            Err(DistError::TicketUnreadable { .. })
        )
    }

    #[test]
    fn the_ticket_path_is_the_documented_bundle_relative_location() {
        assert_eq!(BUNDLE_TICKET_LOCATION, "Contents/CodeResources");
        assert_eq!(
            ticket_path(Path::new("My.app")),
            Path::new("My.app/Contents/CodeResources")
        );
    }

    #[test]
    fn the_recorded_container_shape_parses() {
        let header = parse_ticket_container(&container(12, 40, *b"g8tk")).expect("parses");
        assert_eq!(header.version, 1);
        assert_eq!(header.cms_len, 12);
        assert_eq!(header.record_len, 40);
    }

    #[test]
    fn containers_outside_the_recorded_shape_refuse_typed() {
        // Empty and truncated headers.
        assert!(is_unreadable(&[]));
        assert!(is_unreadable(b"s8ch\x01\0\0\0"));
        // Wrong magic.
        let mut bad_magic = container(12, 40, *b"g8tk");
        bad_magic[0] = b'x';
        assert!(is_unreadable(&bad_magic));
        // Wrong version.
        let mut bad_version = container(12, 40, *b"g8tk");
        bad_version[4] = 2;
        assert!(is_unreadable(&bad_version));
        // Empty CMS payload.
        assert!(is_unreadable(&container(0, 40, *b"g8tk")));
        // CMS payload overruns the container.
        let mut overrun = container(12, 40, *b"g8tk");
        overrun[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(is_unreadable(&overrun));
        // CMS payload does not start with a DER SEQUENCE.
        let mut not_der = container(12, 40, *b"g8tk");
        not_der[16] = 0x05;
        assert!(is_unreadable(&not_der));
        // Wrong/missing record magic.
        assert!(is_unreadable(&container(12, 40, *b"g8tz")));
        assert!(is_unreadable(&container(12, 2, *b"g8tk")));
        // Empty record or overrunning record.
        assert!(is_unreadable(&container(12, 0, *b"g8tk")));
        let mut record_overrun = container(12, 40, *b"g8tk");
        record_overrun[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(is_unreadable(&record_overrun));
    }
}
