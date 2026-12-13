//! Locating and editing the code region of the executable a re-seal
//! covers (docs/HM-13-SIGN.md §4 step 2; HM-78 adds the strip → re-append
//! path): a binary with an `LC_CODE_SIGNATURE` load command is patched in
//! place (the blob lands exactly in the reserved space), a Mach-O
//! execute-family image without one takes the re-append path (the load
//! command is inserted into the header page and `__LINKEDIT` is resized),
//! a fixture-shaped binary gets the blob appended, and an already-sealed
//! fixture binary is stripped of its trailing `SuperBlob` first (re-seal
//! idempotency). The `Mach-O` header is read little-endian (native 64-bit
//! arm64 layout); the Code Signing blobs inside are big-endian (see
//! [`crate::blob`]).

use crate::blob::{CSMAGIC_EMBEDDED_SIGNATURE, read_be32};
use crate::error::{SignError, SignResult};

/// The 64-bit little-endian `Mach-O` magic (`MH_MAGIC_64`).
const MH_MAGIC_64: u32 = 0xFEED_FACF;
/// `LC_CODE_SIGNATURE` (0x1d): points at the reserved signature space.
pub(crate) const LC_CODE_SIGNATURE: u32 = 0x1D;
/// `LC_SEGMENT_64` (0x19): one 64-bit segment command.
const LC_SEGMENT_64: u32 = 0x19;
/// `MH_EXECUTE` (0x2): a demand-paged executable.
const MH_EXECUTE: u32 = 0x2;
/// `MH_DYLIB` (0x6): a dynamically linked shared library.
const MH_DYLIB: u32 = 0x6;
/// `MH_BUNDLE` (0x8): a dynamically linked bundle.
const MH_BUNDLE: u32 = 0x8;
/// The `mach_header_64` size, in bytes.
const HEADER_SIZE: usize = 32;
/// One load-command entry (`LC_CODE_SIGNATURE` carries `dataoff` and
/// `datasize` after the standard two fields), in bytes; carried as the
/// `u32` the wire format writes and widened at the byte-offset sites.
const SIGNATURE_COMMAND_SIZE: u32 = 16;
/// The `LC_SEGMENT_64` command size (through its no-section tail).
const SEGMENT_COMMAND_SIZE: usize = 72;
/// The header-page room an inserted load command must stay inside: load
/// commands live in the zero padding of the first `__TEXT` page, and
/// real images keep that region well below 0x1000 bytes (the smallest
/// page size the toolchain emits). Beyond it the edit fails closed
/// instead of clobbering segment data.
const HEADER_ROOM: usize = 0x1000;
/// The arm64 page size `__LINKEDIT` vmsize is aligned to.
const LINKEDIT_PAGE: u64 = 0x4000;

/// How the re-seal writes the blob.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SealMechanism {
    /// The binary declares `LC_CODE_SIGNATURE`; the blob is written at
    /// `dataoff` and zero-padded within `datasize` (the load command
    /// needs no rewrite).
    Patched {
        /// The reserved blob offset (`dataoff`).
        dataoff: u32,
        /// The reserved blob space (`datasize`).
        datasize: u32,
    },
    /// No load command (fixture-shaped binary): the blob is appended at
    /// the end of the code region. Whether a prior blob was stripped is
    /// carried by [`CodeRegion::stripped`], not here: the write is the
    /// same append either way, so re-seals report identically.
    Appended,
    /// A Mach-O execute-family image without a reserved region (HM-78):
    /// the existing signature — if any — was stripped, a fresh
    /// `LC_CODE_SIGNATURE` load command was inserted into the header
    /// page and `__LINKEDIT` was resized to cover the blob.
    ReAppended,
}

/// The code region of one executable: everything a re-seal hashes into
/// code slots, plus how the blob will be written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CodeRegion {
    /// The bytes `[0, code_len)` the code slots cover.
    pub code_len: u32,
    /// The length of the trailing `SuperBlob` removed before re-sealing,
    /// when the binary was already sealed (re-seal idempotency).
    pub stripped: Option<u32>,
    /// The write mechanism of the next seal.
    pub mechanism: SealMechanism,
}

/// Resolves the code region of `executable` bytes (docs/HM-13-SIGN.md
/// §4 step 2). An `LC_CODE_SIGNATURE` region that does not end the file
/// is malformed (the blob must be the final bytes for `codesign` to
/// verify it); a trailing signature magic that does not parse as a
/// well-formed `SuperBlob` fails closed (`HBR-0808`).
///
/// # Errors
///
/// [`SignError::MalformedSignature`] when a declared or trailing
/// signature cannot be reconciled with the file bytes.
pub fn resolve(executable: &[u8]) -> SignResult<CodeRegion> {
    if let Some(region) = resolve_load_command(executable)? {
        return Ok(region);
    }
    resolve_trailing_blob(executable)
}

/// The `LC_CODE_SIGNATURE` path: when the header parses and declares a
/// signature region, the code extent is `[0, dataoff)`.
fn resolve_load_command(executable: &[u8]) -> SignResult<Option<CodeRegion>> {
    let bad = |detail: String| SignError::MalformedSignature { detail };
    if executable.len() < HEADER_SIZE || read_le32(executable, 0) != MH_MAGIC_64 {
        return Ok(None); // not a Mach-O we patch: fixture bytes, appended below
    }
    let ncmds = read_le32(executable, 16) as usize;
    let mut offset = HEADER_SIZE;
    for _ in 0..ncmds {
        let Some(cmd) = read_le32_checked(executable, offset) else {
            return Err(bad(format!("load command at {offset} overflows the file")));
        };
        let Some(cmdsize) = read_le32_checked(executable, offset + 4) else {
            return Err(bad(format!(
                "load command size at {offset} overflows the file"
            )));
        };
        if (cmdsize as usize) < 8 || offset + cmdsize as usize > executable.len() {
            return Err(bad(format!(
                "load command at {offset} declares size {cmdsize} beyond the file"
            )));
        }
        if cmd == LC_CODE_SIGNATURE {
            if (cmdsize as usize) < cmd_size() {
                return Err(bad("LC_CODE_SIGNATURE command is truncated".to_owned()));
            }
            let dataoff = read_le32(executable, offset + 8);
            let datasize = read_le32(executable, offset + 12);
            if dataoff as usize > executable.len() {
                return Err(bad(format!(
                    "LC_CODE_SIGNATURE dataoff {dataoff} overflows the file"
                )));
            }
            if dataoff.checked_add(datasize).map(|end| end as usize) != Some(executable.len()) {
                return Err(bad(format!(
                    "LC_CODE_SIGNATURE reserves [{dataoff}, {}), but the file is {} bytes",
                    u64::from(dataoff) + u64::from(datasize),
                    executable.len()
                )));
            }
            return Ok(Some(CodeRegion {
                code_len: dataoff,
                stripped: None,
                mechanism: SealMechanism::Patched { dataoff, datasize },
            }));
        }
        offset += cmdsize as usize;
    }
    Ok(None)
}

/// The flat-binary path: an already-sealed binary carries a trailing,
/// self-consistent `SuperBlob` (its own length reaches exactly EOF) that
/// the re-seal strips; anything else seals the whole file.
fn resolve_trailing_blob(executable: &[u8]) -> SignResult<CodeRegion> {
    let len = executable.len();
    let mut candidate = 8_usize;
    while candidate <= len {
        let offset = len - candidate;
        if read_be32(executable, offset) == Some(CSMAGIC_EMBEDDED_SIGNATURE) {
            if read_be32(executable, offset + 4) != Some(narrow(candidate)?) {
                return Err(SignError::MalformedSignature {
                    detail: format!(
                        "trailing signature magic at {offset} declares length {} but the file \
                         ends {} bytes later",
                        read_be32(executable, offset + 4).unwrap_or_default(),
                        candidate
                    ),
                });
            }
            // Well-formed: parse the container fully to fail closed here
            // rather than at verify time.
            crate::blob::SuperBlob::parse(&executable[offset..])?;
            return Ok(CodeRegion {
                code_len: narrow(offset)?,
                stripped: Some(narrow(candidate)?),
                mechanism: SealMechanism::Appended,
            });
        }
        candidate += 4;
    }
    Ok(CodeRegion {
        code_len: narrow(len)?,
        stripped: None,
        mechanism: SealMechanism::Appended,
    })
}

/// Narrows a byte count to the `u32` the Code Signing format carries;
/// anything past the 32-bit extent fails closed (`HBR-0809`).
///
/// # Errors
///
/// [`SignError::BlobSpaceExhausted`] when `value` exceeds `u32::MAX`.
pub(crate) fn narrow(value: usize) -> SignResult<u32> {
    u32::try_from(value).map_err(|_| SignError::BlobSpaceExhausted {
        detail: format!("{value} exceeds the 32-bit Code Signing extent"),
    })
}

/// Composes the sealed executable: the code region, the blob, and — for
/// a patched seal — the zero padding to the reserved size. A blob larger
/// than the reserved space fails closed (`HBR-0809`).
///
/// # Errors
///
/// [`SignError::BlobSpaceExhausted`] when the blob exceeds `datasize`
/// (patched) or the executable exceeds the 32-bit extent.
pub fn compose(region: &CodeRegion, executable: &[u8], blob: &[u8]) -> SignResult<Vec<u8>> {
    let code_len = region.code_len as usize;
    if executable.len() < code_len {
        return Err(SignError::MalformedSignature {
            detail: format!(
                "code region {} exceeds the {} executable bytes",
                code_len,
                executable.len()
            ),
        });
    }
    let mut out = executable[..code_len].to_vec();
    match region.mechanism {
        SealMechanism::Patched { dataoff, datasize } => {
            let reserved = datasize as usize;
            if blob.len() > reserved {
                return Err(SignError::BlobSpaceExhausted {
                    detail: format!(
                        "the re-sealed blob is {} bytes but LC_CODE_SIGNATURE reserves {}",
                        blob.len(),
                        reserved
                    ),
                });
            }
            debug_assert_eq!(dataoff as usize, code_len);
            out.extend_from_slice(blob);
            out.resize(code_len + reserved, 0);
        }
        // The re-append write itself goes through `append_signature`
        // (load-command insertion + `__LINKEDIT` resize); a re-append
        // region reaching `compose` writes the same plain append after
        // the code extent.
        SealMechanism::Appended | SealMechanism::ReAppended => {
            out.extend_from_slice(blob);
        }
    }
    if out.len() > u32::MAX as usize {
        return Err(SignError::BlobSpaceExhausted {
            detail: format!(
                "the sealed executable exceeds the 32-bit extent: {}",
                out.len()
            ),
        });
    }
    Ok(out)
}

fn read_le32(bytes: &[u8], offset: usize) -> u32 {
    read_le32_checked(bytes, offset).unwrap_or_else(|| unreachable!("caller bounds-checked"))
}

fn read_le32_checked(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes(slice.try_into().expect("4-byte slice")))
}

fn read_le64_checked(bytes: &[u8], offset: usize) -> Option<u64> {
    let slice = bytes.get(offset..offset + 8)?;
    Some(u64::from_le_bytes(slice.try_into().expect("8-byte slice")))
}

fn patch_le32(out: &mut [u8], offset: usize, value: u32) {
    out[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn patch_le64(out: &mut [u8], offset: usize, value: u64) {
    out[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
}

/// Page-aligns `value` up to the `__LINKEDIT` page size.
fn align_up(value: u64) -> u64 {
    value.div_ceil(LINKEDIT_PAGE) * LINKEDIT_PAGE
}

/// The signature-command size widened to the byte-offset arithmetic.
fn cmd_size() -> usize {
    SIGNATURE_COMMAND_SIZE as usize
}

/// One `LC_CODE_SIGNATURE` command inside the header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SignatureCommand {
    /// The byte offset of the command inside the image.
    pub(crate) offset: usize,
    /// The reserved blob offset (`dataoff`).
    pub(crate) dataoff: u32,
    /// The reserved blob space (`datasize`).
    pub(crate) datasize: u32,
}

/// The parsed header shape of one Mach-O image (HM-78): what the seal
/// and the strip need to edit the load-command region.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ImageShape {
    /// The filetype is one of `MH_EXECUTE`, `MH_DYLIB`, `MH_BUNDLE` —
    /// the images that take load-command edits. `MH_OBJECT` and other
    /// filetypes keep the fixture path.
    pub(crate) execute_family: bool,
    pub(crate) ncmds: u32,
    pub(crate) sizeofcmds: u32,
    /// The declared signature region, when the header carries one.
    pub(crate) signature: Option<SignatureCommand>,
    /// The byte offset of the `__LINKEDIT` segment command.
    pub(crate) linkedit_cmd: Option<usize>,
}

/// Parses the header shape of `executable`; `None` for non-Mach-O bytes
/// (the fixture path). Malformed headers fail closed with `HBR-0808`,
/// exactly like [`resolve`].
pub(crate) fn image_shape(executable: &[u8]) -> SignResult<Option<ImageShape>> {
    let bad = |detail: String| SignError::MalformedSignature { detail };
    if executable.len() < HEADER_SIZE || read_le32(executable, 0) != MH_MAGIC_64 {
        return Ok(None);
    }
    let filetype = read_le32_checked(executable, 12)
        .ok_or_else(|| bad("mach_header truncated before the filetype".to_owned()))?;
    let ncmds = read_le32_checked(executable, 16)
        .ok_or_else(|| bad("mach_header truncated before ncmds".to_owned()))?;
    let sizeofcmds = read_le32_checked(executable, 20)
        .ok_or_else(|| bad("mach_header truncated before sizeofcmds".to_owned()))?;
    let mut shape = ImageShape {
        execute_family: matches!(filetype, MH_EXECUTE | MH_DYLIB | MH_BUNDLE),
        ncmds,
        sizeofcmds,
        signature: None,
        linkedit_cmd: None,
    };
    let mut offset = HEADER_SIZE;
    let header_end = HEADER_SIZE + sizeofcmds as usize;
    for _ in 0..ncmds {
        let Some(cmd) = read_le32_checked(executable, offset) else {
            return Err(bad(format!("load command at {offset} overflows the file")));
        };
        let Some(cmdsize) = read_le32_checked(executable, offset + 4) else {
            return Err(bad(format!(
                "load command size at {offset} overflows the file"
            )));
        };
        if (cmdsize as usize) < 8 || offset + cmdsize as usize > executable.len() {
            return Err(bad(format!(
                "load command at {offset} declares size {cmdsize} beyond the file"
            )));
        }
        if cmd == LC_CODE_SIGNATURE {
            if (cmdsize as usize) < cmd_size() {
                return Err(bad("LC_CODE_SIGNATURE command is truncated".to_owned()));
            }
            let dataoff = read_le32(executable, offset + 8);
            let datasize = read_le32(executable, offset + 12);
            if dataoff as usize > executable.len() {
                return Err(bad(format!(
                    "LC_CODE_SIGNATURE dataoff {dataoff} overflows the file"
                )));
            }
            if dataoff.checked_add(datasize).map(|end| end as usize) != Some(executable.len()) {
                return Err(bad(format!(
                    "LC_CODE_SIGNATURE reserves [{dataoff}, {}), but the file is {} bytes",
                    u64::from(dataoff) + u64::from(datasize),
                    executable.len()
                )));
            }
            shape.signature = Some(SignatureCommand {
                offset,
                dataoff,
                datasize,
            });
        }
        if cmd == LC_SEGMENT_64
            && (cmdsize as usize) >= SEGMENT_COMMAND_SIZE
            && is_segment_named(executable, offset, b"__LINKEDIT")
        {
            shape.linkedit_cmd = Some(offset);
        }
        offset += cmdsize as usize;
    }
    if offset > header_end {
        return Err(bad(format!(
            "load commands run past sizeofcmds ({offset} > {header_end})"
        )));
    }
    Ok(Some(shape))
}

/// Whether the segment command at `offset` carries `name` (16-byte
/// NUL-padded `segname`).
fn is_segment_named(bytes: &[u8], offset: usize, name: &[u8]) -> bool {
    let Some(segname) = bytes.get(offset + 8..offset + 8 + 16) else {
        return false;
    };
    segname.starts_with(name) && segname[name.len()..].iter().all(|byte| *byte == 0)
}

/// The post-seal shape of one Mach-O image: the hashed code extent, the
/// declared signature region and the `__LINKEDIT` segment the seal
/// resized. This is what the report and the verifier read back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachOImageInfo {
    /// The bytes `[0, code_len)` the code slots cover (the blob offset).
    pub code_len: u32,
    /// The declared blob offset (`dataoff`, `= code_len` after a seal).
    pub dataoff: u32,
    /// The declared blob space (`datasize`).
    pub datasize: u32,
    /// The header command count after the seal.
    pub ncmds: u32,
    /// The header command size after the seal.
    pub sizeofcmds: u32,
    /// The `__LINKEDIT` segment file offset.
    pub linkedit_fileoff: u64,
    /// The `__LINKEDIT` segment file size after the seal.
    pub linkedit_filesize: u64,
    /// The `__LINKEDIT` segment vmsize after the seal (page-aligned).
    pub linkedit_vmsize: u64,
}

impl MachOImageInfo {
    /// The signature blob bytes of a sealed image: the declared
    /// `[dataoff, dataoff + datasize)` extent.
    ///
    /// # Errors
    ///
    /// [`SignError::MalformedSignature`] when the extent does not land
    /// inside the sealed bytes.
    pub fn signature_bytes<'a>(&self, sealed: &'a [u8]) -> SignResult<&'a [u8]> {
        let start = self.dataoff as usize;
        let end = start.checked_add(self.datasize as usize).ok_or_else(|| {
            SignError::MalformedSignature {
                detail: format!(
                    "signature extent [{}, +{}) overflows",
                    self.dataoff, self.datasize
                ),
            }
        })?;
        sealed
            .get(start..end)
            .ok_or_else(|| SignError::MalformedSignature {
                detail: format!(
                    "signature extent [{}, {}) lands outside the {} sealed bytes",
                    self.dataoff,
                    end,
                    sealed.len()
                ),
            })
    }
}

/// Reads the `__LINKEDIT` segment fields of `out` (the seal target).
fn linkedit_fields(out: &[u8], cmd_offset: usize) -> SignResult<(u64, u64, u64)> {
    let vmaddr =
        read_le64_checked(out, cmd_offset + 24).ok_or_else(|| SignError::MalformedSignature {
            detail: "__LINKEDIT command truncated before vmaddr".to_owned(),
        })?;
    let fileoff =
        read_le64_checked(out, cmd_offset + 40).ok_or_else(|| SignError::MalformedSignature {
            detail: "__LINKEDIT command truncated before fileoff".to_owned(),
        })?;
    let filesize =
        read_le64_checked(out, cmd_offset + 48).ok_or_else(|| SignError::MalformedSignature {
            detail: "__LINKEDIT command truncated before filesize".to_owned(),
        })?;
    Ok((vmaddr, fileoff, filesize))
}

/// Resizes the `__LINKEDIT` segment of `out` to cover `[fileoff,
/// total_len)`: `filesize` exactly, `vmsize` page-aligned. Returns
/// whether a `__LINKEDIT` command was found.
fn resize_linkedit(out: &mut [u8], total_len: u64) -> SignResult<bool> {
    let ncmds = read_le32(out, 16) as usize;
    let mut offset = HEADER_SIZE;
    for _ in 0..ncmds {
        let Some(cmd) = read_le32_checked(out, offset) else {
            return Err(SignError::MalformedSignature {
                detail: format!("load command at {offset} overflows during the resize"),
            });
        };
        let Some(cmdsize) = read_le32_checked(out, offset + 4) else {
            return Err(SignError::MalformedSignature {
                detail: format!("load command size at {offset} overflows during the resize"),
            });
        };
        if cmd == LC_SEGMENT_64
            && (cmdsize as usize) >= SEGMENT_COMMAND_SIZE
            && is_segment_named(out, offset, b"__LINKEDIT")
        {
            let (_, fileoff, _) = linkedit_fields(out, offset)?;
            if fileoff > total_len {
                return Err(SignError::MachOEdit {
                    detail: format!(
                        "__LINKEDIT fileoff {fileoff} lies past the {total_len}-byte image"
                    ),
                });
            }
            let filesize = total_len - fileoff;
            patch_le64(out, offset + 48, filesize);
            patch_le64(out, offset + 32, align_up(filesize));
            return Ok(true);
        }
        offset += cmdsize as usize;
    }
    Ok(false)
}

/// Strips the embedded signature of a Mach-O image: the
/// `LC_CODE_SIGNATURE` load command is removed from the header (the
/// command region closes up, `ncmds`/`sizeofcmds` shrink, the vacated 16
/// bytes are zero-filled), the file is truncated at `dataoff` — keeping
/// the pre-seal extent, padding included — and `__LINKEDIT` shrinks to
/// the truncated extent. An image without a signature region (or
/// non-Mach-O bytes) comes back unchanged — the strip is idempotent and
/// the exact inverse of [`append_signature`].
///
/// # Errors
///
/// [`SignError::MalformedSignature`] when the header does not parse.
pub fn strip_signature(executable: &[u8]) -> SignResult<Vec<u8>> {
    let Some(shape) = image_shape(executable)? else {
        return Ok(executable.to_vec());
    };
    let Some(signature) = shape.signature else {
        return Ok(executable.to_vec());
    };
    let header_end = HEADER_SIZE + shape.sizeofcmds as usize;
    let size = cmd_size();
    let cmd_end = signature.offset + size;
    let dataoff = signature.dataoff as usize;
    let mut out = executable[..dataoff].to_vec();
    // Close the command region up: shift the commands after the
    // signature command left by 16 bytes and zero-fill the vacated tail.
    out.copy_within(cmd_end..header_end, signature.offset);
    out[header_end - size..header_end].fill(0);
    patch_le32(&mut out, 16, shape.ncmds - 1);
    patch_le32(
        &mut out,
        20,
        shape
            .sizeofcmds
            .checked_sub(SIGNATURE_COMMAND_SIZE)
            .ok_or_else(|| SignError::MalformedSignature {
                detail: "sizeofcmds is smaller than the signature command".to_owned(),
            })?,
    );
    resize_linkedit(&mut out, u64::from(signature.dataoff))?;
    Ok(out)
}

/// Appends the signature `blob` to a Mach-O execute-family image without
/// a declared signature region (HM-78's re-append): a fresh
/// `LC_CODE_SIGNATURE` load command is inserted into the header page
/// (`ncmds`/`sizeofcmds` grow), `__LINKEDIT` is resized to cover the
/// blob and the blob lands at the end of the file.
///
/// # Errors
///
/// [`SignError::MachOEdit`] (`HBR-1403`) when the bytes are not a Mach-O
/// image, the filetype does not take load-command edits, the image
/// already declares a signature region (strip it first), no `__LINKEDIT`
/// segment exists, or the header page has no room for the command.
/// [`SignError::MalformedSignature`] when the header does not parse.
pub fn append_signature(executable: &[u8], blob: &[u8]) -> SignResult<Vec<u8>> {
    let Some(shape) = image_shape(executable)? else {
        return Err(SignError::MachOEdit {
            detail: "the executable is not a Mach-O image".to_owned(),
        });
    };
    if shape.signature.is_some() {
        return Err(SignError::MachOEdit {
            detail: "the image already declares LC_CODE_SIGNATURE; strip it before \
                     re-appending"
                .to_owned(),
        });
    }
    if !shape.execute_family {
        return Err(SignError::MachOEdit {
            detail: "the Mach-O filetype does not take load-command edits".to_owned(),
        });
    }
    let header_end = HEADER_SIZE + shape.sizeofcmds as usize;
    if header_end + cmd_size() > HEADER_ROOM {
        return Err(SignError::MachOEdit {
            detail: format!(
                "the header page has no room for the signature load command: the command \
                 region ends at {header_end}"
            ),
        });
    }
    // The command overwrites padding, so the 16 bytes must actually be
    // padding — fail closed on any nonzero byte rather than clobbering
    // data (HBR-1403).
    if executable[header_end..header_end + cmd_size()]
        .iter()
        .any(|byte| *byte != 0)
    {
        return Err(SignError::MachOEdit {
            detail: "the header page has no zero padding for the signature load command".to_owned(),
        });
    }
    let dataoff = narrow(executable.len())?;
    let datasize = narrow(blob.len())?;
    let mut out = Vec::with_capacity(executable.len() + blob.len());
    // The command overwrites 16 bytes of the header-page padding: the
    // file does not grow by the command, `dataoff` stays the original
    // extent and only the blob extends the file.
    out.extend_from_slice(&executable[..header_end]);
    out.extend_from_slice(&LC_CODE_SIGNATURE.to_le_bytes());
    out.extend_from_slice(&SIGNATURE_COMMAND_SIZE.to_le_bytes());
    out.extend_from_slice(&dataoff.to_le_bytes());
    out.extend_from_slice(&datasize.to_le_bytes());
    out.extend_from_slice(&executable[header_end + cmd_size()..]);
    patch_le32(&mut out, 16, shape.ncmds + 1);
    patch_le32(
        &mut out,
        20,
        shape
            .sizeofcmds
            .checked_add(SIGNATURE_COMMAND_SIZE)
            .ok_or_else(|| SignError::BlobSpaceExhausted {
                detail: "sizeofcmds overflows the 32-bit header field".to_owned(),
            })?,
    );
    let total = u64::from(dataoff) + u64::from(datasize);
    if !resize_linkedit(&mut out, total)? {
        return Err(SignError::MachOEdit {
            detail: "the image carries no __LINKEDIT segment".to_owned(),
        });
    }
    out.extend_from_slice(blob);
    Ok(out)
}

/// Reads back the [`MachOImageInfo`] of a sealed image (the report and
/// the verifier read the post-seal shape from the bytes themselves).
///
/// # Errors
///
/// [`SignError::MalformedSignature`] when the header does not parse or
/// the image carries no signature region.
pub(crate) fn image_info(sealed: &[u8]) -> SignResult<MachOImageInfo> {
    let bad = |detail: String| SignError::MalformedSignature { detail };
    let Some(shape) = image_shape(sealed)? else {
        return Err(bad("the sealed executable is not a Mach-O image".to_owned()));
    };
    let Some(signature) = shape.signature else {
        return Err(bad(
            "the sealed image declares no LC_CODE_SIGNATURE region".to_owned()
        ));
    };
    let Some(linkedit_cmd) = shape.linkedit_cmd else {
        return Err(bad(
            "the sealed image carries no __LINKEDIT segment".to_owned()
        ));
    };
    let (_, fileoff, filesize) = linkedit_fields(sealed, linkedit_cmd)?;
    let vmsize = read_le64_checked(sealed, linkedit_cmd + 32)
        .ok_or_else(|| bad("__LINKEDIT command truncated before vmsize".to_owned()))?;
    Ok(MachOImageInfo {
        code_len: signature.dataoff,
        dataoff: signature.dataoff,
        datasize: signature.datasize,
        ncmds: shape.ncmds,
        sizeofcmds: shape.sizeofcmds,
        linkedit_fileoff: fileoff,
        linkedit_filesize: filesize,
        linkedit_vmsize: vmsize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blob::{Slot, SuperBlob};

    /// A minimal little-endian `Mach-O` header with `ncmds` no-op-ish
    /// commands (a zero-effect `LC_CODE_SIGNATURE`-free skeleton).
    fn macho_with_commands(commands: &[(u32, u32, u32, u32)]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&MH_MAGIC_64.to_le_bytes());
        out.extend_from_slice(&0x0100_000Cu32.to_le_bytes()); // cputype arm64
        out.extend_from_slice(&0_u32.to_le_bytes()); // cpusubtype
        out.extend_from_slice(&2_u32.to_le_bytes()); // filetype MH_EXECUTE
        let ncmds = u32::try_from(commands.len()).expect("fixture command count fits u32");
        out.extend_from_slice(&ncmds.to_le_bytes()); // ncmds
        out.extend_from_slice(&(ncmds * 16).to_le_bytes()); // sizeofcmds
        out.extend_from_slice(&0_u32.to_le_bytes()); // flags
        out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
        for (cmd, cmdsize, field0, field1) in commands {
            out.extend_from_slice(&cmd.to_le_bytes());
            out.extend_from_slice(&cmdsize.to_le_bytes());
            out.extend_from_slice(&field0.to_le_bytes());
            out.extend_from_slice(&field1.to_le_bytes());
        }
        out
    }

    /// A `CodeDirectory`-shaped 40-byte payload (valid magic and length).
    fn code_directory_shaped() -> Vec<u8> {
        let mut cd = vec![0_u8; 40];
        cd[0..4].copy_from_slice(&crate::blob::CSMAGIC_CODEDIRECTORY.to_be_bytes());
        cd[4..8].copy_from_slice(&40_u32.to_be_bytes());
        cd
    }

    fn trailing_blob() -> Vec<u8> {
        SuperBlob {
            slots: vec![Slot {
                kind: crate::blob::CSSLOT_CODEDIRECTORY,
                bytes: code_directory_shaped(),
            }],
        }
        .emit()
    }

    #[test]
    fn lc_code_signature_region_is_patched() {
        let header = macho_with_commands(&[(LC_CODE_SIGNATURE, 16, 64, 64)]);
        let mut executable = header.clone(); // 48 bytes of header + command
        executable.resize(64, 0xEE); // code bytes up to dataoff
        executable.resize(64 + 64, 0); // reserved space
        let region = resolve(&executable).expect("resolves");
        assert_eq!(region.code_len, 64);
        assert_eq!(
            region.mechanism,
            SealMechanism::Patched {
                dataoff: 64,
                datasize: 64
            }
        );
    }

    #[test]
    fn lc_code_signature_not_reaching_eof_is_malformed() {
        let header = macho_with_commands(&[(LC_CODE_SIGNATURE, 16, 64, 32)]);
        let mut executable = header;
        executable.resize(100, 0); // reserved space ends before EOF
        let error = resolve(&executable).expect_err("a gapped signature space is malformed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0808");
    }

    #[test]
    fn fixture_binary_appends_the_blob() {
        let executable = vec![0xEE; 64];
        let region = resolve(&executable).expect("resolves");
        assert_eq!(region.code_len, 64);
        assert_eq!(region.mechanism, SealMechanism::Appended);
    }

    #[test]
    fn sealed_fixture_binary_is_stripped_of_its_trailing_blob() {
        let mut executable = vec![0xEE; 64];
        let blob = trailing_blob();
        executable.extend_from_slice(&blob);
        let region = resolve(&executable).expect("resolves");
        assert_eq!(region.code_len, 64);
        assert_eq!(
            region.mechanism,
            SealMechanism::Appended,
            "the write is the same append either way"
        );
        assert_eq!(
            region.stripped,
            Some(u32::try_from(blob.len()).expect("blob fits u32"))
        );
    }

    #[test]
    fn trailing_magic_with_a_lying_length_is_malformed() {
        let mut executable = vec![0xEE; 64];
        let mut blob = trailing_blob();
        // Corrupt the declared length so the trailing magic cannot be
        // reconciled with the bytes that follow it (the length's low
        // byte is the significant one in big-endian).
        blob[7] = 0;
        executable.extend_from_slice(&blob);
        let error = resolve(&executable).expect_err("an unparseable trailing blob fails closed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0808");
    }

    #[test]
    fn compose_pads_the_reserved_space_with_zeros() {
        let region = CodeRegion {
            code_len: 8,
            stripped: None,
            mechanism: SealMechanism::Patched {
                dataoff: 8,
                datasize: 16,
            },
        };
        let sealed = compose(&region, &[0xEE; 8], &[0x11; 10]).expect("fits");
        assert_eq!(sealed.len(), 24);
        assert_eq!(&sealed[8..18], &[0x11; 10]);
        assert_eq!(&sealed[18..], &[0; 6]);
    }

    #[test]
    fn compose_rejects_a_blob_that_overflows_the_reserved_space() {
        let region = CodeRegion {
            code_len: 8,
            stripped: None,
            mechanism: SealMechanism::Patched {
                dataoff: 8,
                datasize: 16,
            },
        };
        let blob = vec![0x11; 17];
        let error = compose(&region, &[0xEE; 8], &blob).expect_err("overflows");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0809");
    }
}
