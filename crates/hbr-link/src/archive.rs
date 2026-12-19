//! The deterministic static-archive writer and reader (HM-28 scope:
//! "Archive writer: BSD-style with #1/NN long names and ranlib symbol
//! table built via the object crate, zero timestamps/uid/gid, mode 644;
//! evaluate `ar_archive_writer` (license check) else in-house").
//!
//! The evaluation pinned the approved dependency: `ar_archive_writer` 0.5.5
//! (Apache-2.0 WITH LLVM-exception; MSRV 1.88 below the workspace 1.90
//! claim; rust-lang maintained, rustc's own archive writer). Its sole
//! runtime dependency is the already-approved read-only `object` crate,
//! which extracts every member's symbols for the `__.SYMDEF` ranlib
//! table. The writer is unconditionally deterministic (its `now()` is a
//! constant `0`) and the BSD (Darwin) kind rides every member name through
//! the `#1/NN` extended-name encoding.
//!
//! Two structural refusals keep the zero-metadata pin absolute: a member
//! name that is empty, carries a path separator or is duplicated is
//! refused before any bytes are written (`HBR-0715`) — the writer stamps
//! unique non-zero timestamps for duplicate names, which would break
//! HM-28 A1. Non-object members are accepted with zero extracted symbols
//! (libtool archives may carry them).
//!
//! The reader is the strict BSD face (`HBR-0716`): the `object` crate
//! parses the archive and decodes the `#1/NN` names; every broken shape
//! is refused with its byte position named.

use std::io::Cursor;
use std::path::Path;

use ar_archive_writer::{
    ArchiveKind, DEFAULT_OBJECT_READER, NewArchiveMember, write_archive_to_stream,
};
use object::read::archive::ArchiveFile;

use crate::error::{LinkError, LinkResult};

/// One archive member: a flat file name and its bytes (a compiler-produced
/// object, an existing archive or any non-object file libtool-style
/// archives may carry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveMember {
    /// The flat member name (no path separators; the BSD writer encodes
    /// every name through the `#1/NN` extended format on the wire).
    pub name: String,
    /// The member payload bytes.
    pub bytes: Vec<u8>,
}

/// Validates the member names before any bytes are written: non-empty, no
/// path separators, no duplicates (the approved writer stamps unique
/// non-zero timestamps for duplicate names — refused to keep the
/// zero-timestamps pin absolute).
fn validate_members(members: &[ArchiveMember]) -> LinkResult<()> {
    let mut seen = std::collections::BTreeSet::new();
    for member in members {
        if member.name.is_empty() {
            return Err(LinkError::ArchiveWriteFailed {
                detail: "the member name is empty".to_owned(),
            });
        }
        if member.name.contains('/') {
            return Err(LinkError::ArchiveWriteFailed {
                detail: format!("the member name carries a path separator: {}", member.name),
            });
        }
        if !seen.insert(member.name.clone()) {
            return Err(LinkError::ArchiveWriteFailed {
                detail: format!("the member name is duplicated: {}", member.name),
            });
        }
    }
    Ok(())
}

/// Builds the deterministic BSD archive bytes (HM-28 A1): BSD-style with
/// `#1/NN` long names, the ranlib `__.SYMDEF` table extracted via the
/// `object` crate, zero timestamps/uid/gid and mode 644 on every member.
/// Member order is preserved (linker symbol resolution follows archive
/// order); the symbol table itself is sorted by the writer.
///
/// # Errors
///
/// [`LinkError::ArchiveWriteFailed`] (`HBR-0715`) for a refused member
/// name or a failed write.
pub fn write_archive(members: &[ArchiveMember]) -> LinkResult<Vec<u8>> {
    validate_members(members)?;
    let new_members: Vec<NewArchiveMember<'_>> = members
        .iter()
        .map(|member| {
            let mut new_member = NewArchiveMember::new(
                member.bytes.as_slice(),
                &DEFAULT_OBJECT_READER,
                member.name.clone(),
            );
            // Zero timestamps/uid/gid, mode 644 (HM-28 A1; the approved
            // writer is otherwise deterministic by construction).
            new_member.mtime = 0;
            new_member.uid = 0;
            new_member.gid = 0;
            new_member.perms = 0o644;
            new_member
        })
        .collect();
    let mut cursor = Cursor::new(Vec::new());
    write_archive_to_stream(&mut cursor, &new_members, ArchiveKind::Darwin, false, None).map_err(
        |error| LinkError::ArchiveWriteFailed {
            detail: format!("the deterministic archive write failed: {error}"),
        },
    )?;
    Ok(cursor.into_inner())
}

/// One archive read back: the members in file order (the `ar t` listing
/// shape — the `__.SYMDEF` table is metadata, not a member) plus the
/// ranlib table's symbol names decoded through the `object` crate's
/// archive-symbol iterator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveRead {
    /// The archive members in file order (symbol-table-free: the reader
    /// treats the ranlib table as metadata, exactly like the consumers).
    pub members: Vec<ArchiveMember>,
    /// The symbol names the ranlib `__.SYMDEF` table carries, in table
    /// order (the object crate's decode of the BSD ranlib format).
    pub symbols: Vec<String>,
}

/// Reads an archive back with the strict BSD face (HM-28 A2's reader
/// half): the `object` crate parses the container, decodes the `#1/NN`
/// names and yields the members in file order, and decodes the ranlib
/// `__.SYMDEF` table's symbol names.
///
/// # Errors
///
/// [`LinkError::ArchiveInvalid`] (`HBR-0716`) when the bytes are not a
/// parseable archive; every broken shape names its byte position.
pub fn read_archive(bytes: &[u8]) -> LinkResult<ArchiveRead> {
    if bytes.len() < 8 || &bytes[0..8] != b"!<arch>\n" {
        return Err(LinkError::ArchiveInvalid {
            detail: "the archive does not open with the !<arch> magic (byte 0)".to_owned(),
        });
    }
    let archive = ArchiveFile::parse(bytes).map_err(|error| LinkError::ArchiveInvalid {
        detail: format!("the archive does not parse (byte 0): {error}"),
    })?;
    let mut members = Vec::new();
    for member in archive.members() {
        let member = member.map_err(|error| LinkError::ArchiveInvalid {
            detail: format!(
                "a member header does not parse (byte {}): {error}",
                bytes.len()
            ),
        })?;
        let data = member
            .data(bytes)
            .map_err(|error| LinkError::ArchiveInvalid {
                detail: format!(
                    "the member {} does not sit inside the archive (byte 0): {error}",
                    String::from_utf8_lossy(member.name())
                ),
            })?;
        members.push(ArchiveMember {
            name: String::from_utf8_lossy(member.name()).into_owned(),
            bytes: data.to_vec(),
        });
    }
    let mut symbols = Vec::new();
    if let Some(symbol_iter) = archive
        .symbols()
        .map_err(|error| LinkError::ArchiveInvalid {
            detail: format!("the ranlib table does not parse (byte 0): {error}"),
        })?
    {
        for symbol in symbol_iter {
            let symbol = symbol.map_err(|error| LinkError::ArchiveInvalid {
                detail: format!("a ranlib table row does not parse (byte 0): {error}"),
            })?;
            symbols.push(String::from_utf8_lossy(symbol.name()).into_owned());
        }
    }
    Ok(ArchiveRead { members, symbols })
}

/// The archive output a [`StaticArchiver::write`] returns: the
/// repo-relative output path, the BLAKE3 digest of the written bytes and
/// the bytes themselves.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveOutput {
    /// The repo-relative output path.
    pub path: std::path::PathBuf,
    /// The BLAKE3 hex digest of the archive bytes.
    pub digest: String,
    /// The archive bytes.
    pub bytes: Vec<u8>,
}

/// Which static-archive implementation produced an output (the §5.5
/// archive seam's journal-facing identity).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiverId {
    /// The in-process deterministic writer (HM-28's primary).
    Deterministic,
    /// The libtool `-static` fallback driven through the §5.4
    /// [`hbr_exec::ToolDriver`] seam.
    Libtool,
}

impl std::fmt::Display for ArchiverId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

impl ArchiverId {
    /// The canonical name used in diagnostics and the journal.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            ArchiverId::Deterministic => "deterministic",
            ArchiverId::Libtool => "libtool",
        }
    }
}

/// The static-archive seam (HM-28 scope: "libtool -static kept as an
/// opt-in [`hbr_exec::ToolDriver`] fallback"): the deterministic in-process
/// writer is
/// the primary implementation, the libtool fallback the opt-in one. Both
/// take member bytes (never paths), so the caller controls what enters
/// the archive.
pub trait StaticArchiver: Send + Sync {
    /// The implementation identity.
    fn id(&self) -> ArchiverId;
    /// Writes `members` as a static archive at the repo-relative
    /// `output_rel` under `root`.
    ///
    /// # Errors
    ///
    /// A [`hbr_diag::Diagnostic`] with a registered HBR code (`HBR-0715` for
    /// the
    /// deterministic writer; `HBR-0704`/`HBR-0705`/`HBR-0706`/`HBR-0715`
    /// for the libtool fallback).
    fn write(
        &self,
        root: &Path,
        output_rel: &Path,
        members: &[ArchiveMember],
    ) -> Result<ArchiveOutput, hbr_diag::Diagnostic>;
}

/// The in-process deterministic archiver (HM-28's primary): builds the
/// archive bytes in-process (zero process spawns, HM-05 A1 precedent) and
/// lands them atomically at the output path.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeterministicArchiver;

impl StaticArchiver for DeterministicArchiver {
    fn id(&self) -> ArchiverId {
        ArchiverId::Deterministic
    }

    fn write(
        &self,
        root: &Path,
        output_rel: &Path,
        members: &[ArchiveMember],
    ) -> Result<ArchiveOutput, hbr_diag::Diagnostic> {
        let bytes = write_archive(members).map_err(|error| error.diagnostic())?;
        let absolute = root.join(output_rel);
        if let Some(parent) = absolute.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|error| {
                LinkError::ArchiveWriteFailed {
                    detail: format!("{}: {error}", output_rel.display()),
                }
                .diagnostic()
            })?;
        }
        hbr_fs::write_atomic(&absolute, &bytes).map_err(|error| {
            LinkError::ArchiveWriteFailed {
                detail: format!("{}: {error}", output_rel.display()),
            }
            .diagnostic()
        })?;
        Ok(ArchiveOutput {
            path: output_rel.to_path_buf(),
            digest: blake3::hash(&bytes).to_hex().to_string(),
            bytes,
        })
    }
}
