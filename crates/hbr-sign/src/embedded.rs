//! Locating the code region of the executable a re-seal covers
//! (docs/HM-13-SIGN.md §4 step 2): a binary with an `LC_CODE_SIGNATURE`
//! load command is patched in place (the blob lands exactly in the
//! reserved space), a fixture-shaped binary without one gets the blob
//! appended, and an already-sealed fixture binary is stripped of its
//! trailing `SuperBlob` first (re-seal idempotency). The `Mach-O` header is
//! read little-endian (native 64-bit arm64 layout); the Code Signing
//! blobs inside are big-endian (see [`crate::blob`]).

use crate::blob::{CSMAGIC_EMBEDDED_SIGNATURE, read_be32};
use crate::error::{SignError, SignResult};

/// The 64-bit little-endian `Mach-O` magic (`MH_MAGIC_64`).
const MH_MAGIC_64: u32 = 0xFEED_FACF;
/// `LC_CODE_SIGNATURE` (0x1d): points at the reserved signature space.
const LC_CODE_SIGNATURE: u32 = 0x1D;
/// The `mach_header_64` size, in bytes.
const HEADER_SIZE: usize = 32;
/// One load-command entry (`LC_CODE_SIGNATURE` carries `dataoff` and
/// `datasize` after the standard two fields).
const SIGNATURE_COMMAND_SIZE: usize = 16;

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
            if (cmdsize as usize) < SIGNATURE_COMMAND_SIZE {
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
        SealMechanism::Appended => {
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
