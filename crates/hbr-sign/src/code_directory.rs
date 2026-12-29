//! The `CS_CodeDirectory` (docs/HM-13-SIGN.md §3.2–§3.3, version
//! `0x20400`): the hashed identity of one executable — code-slot page
//! hashes over the signed code extent, special-slot hashes over the
//! `Info.plist`, the requirements set and the resources manifest — encoded
//! exactly per Apple's `cs_blobs.h` layout.

use sha2::{Digest, Sha256};

use crate::blob::read_be32;
use crate::error::{SignError, SignResult};

/// `CS_ADHOC`: the ad-hoc signature flag.
pub const CS_ADHOC: u32 = 0x2;
/// `CS_RUNTIME`: the hardened-runtime signature flag (HM-78 scope:
/// "`CS_ADHOC` and runtime flags"). The `runtime` minimum-version field
/// (a `0x20500`-layout extension) stays fenced.
pub const CS_RUNTIME: u32 = 0x1_0000;
/// `CS_EXECSEG_MAIN_BINARY`: the exec-segment flag of a main executable.
pub const CS_EXECSEG_MAIN_BINARY: u64 = 0x1;
/// `CS_HASHTYPE_SHA256`: the `CodeDirectory` hash type of this re-seal.
pub const CS_HASHTYPE_SHA256: u8 = 2;
/// The `CodeDirectory` version emitted: `0x20400` (through `execSegFlags`).
pub const CD_VERSION: u32 = 0x0002_0400;
/// The log2 page size (4096-byte code pages).
pub const PAGE_SIZE_LOG2: u8 = 12;
/// The page size in bytes.
pub const PAGE_SIZE: usize = 1 << PAGE_SIZE_LOG2;
/// The fixed header size through `execSegFlags`.
/// The fixed `CodeDirectory` header size (through `execSegFlags`),
/// shared with the reserve arithmetic of the re-append path.
pub(crate) const CD_HEADER_SIZE: usize = 88;

/// One special slot of the `CodeDirectory`: the hash of everything the
/// signature covers besides the executable pages. The number is the slot
/// index Apple's `cs_blobs.h` assigns (the encoded hash array stores them
/// in reverse slot order: slot −n first, slot −1 last before
/// `hashOffset`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecialSlot {
    /// Slot −1: the `Contents/Info.plist` bytes.
    Info,
    /// Slot −2: the requirements-set blob.
    Requirements,
    /// Slot −3: the `Contents/_CodeSignature/CodeResources` bytes.
    Resources,
    /// Slot −5: the entitlements blob (HM-78 scope).
    Entitlements,
    /// Slot −7: the DER entitlements blob (HM-78 scope).
    DerEntitlements,
}

impl SpecialSlot {
    /// The slot number (negative on Apple's numbering; carried here as
    /// the magnitude).
    #[must_use]
    pub const fn slot(self) -> u32 {
        match self {
            SpecialSlot::Info => 1,
            SpecialSlot::Requirements => 2,
            SpecialSlot::Resources => 3,
            SpecialSlot::Entitlements => 5,
            SpecialSlot::DerEntitlements => 7,
        }
    }

    /// The special slot a `CodeDirectory` hash-array position covers:
    /// position `i` (0-based) is slot −(i+1). Positions of slots the
    /// crate does not carry (−4 top dir, −6 unused) return `None` and
    /// are zero-filled on encode.
    #[must_use]
    pub const fn from_slot(slot: u32) -> Option<Self> {
        match slot {
            1 => Some(SpecialSlot::Info),
            2 => Some(SpecialSlot::Requirements),
            3 => Some(SpecialSlot::Resources),
            5 => Some(SpecialSlot::Entitlements),
            7 => Some(SpecialSlot::DerEntitlements),
            _ => None,
        }
    }

    /// The canonical carry order of the bundle re-seal: slot −1, −2, −3.
    #[must_use]
    pub const fn carry_order() -> [SpecialSlot; 3] {
        [
            SpecialSlot::Info,
            SpecialSlot::Requirements,
            SpecialSlot::Resources,
        ]
    }
}

/// A built `CodeDirectory`: the identity string, the special-slot hashes
/// (carried in [`SpecialSlot::carry_order`] order, slot −1 first; the
/// encoder writes them in reverse slot order as the format requires) and
/// the code-slot page hashes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CodeDirectory {
    /// The bundle identifier (`CFBundleIdentifier`).
    pub identifier: String,
    /// The directory flags (`CS_ADHOC` for this re-seal).
    pub flags: u32,
    /// The bytes of the executable covered by the code slots.
    pub code_limit: u32,
    /// The exec-segment extent (the executable text, `= code_limit`).
    pub exec_seg_limit: u64,
    /// The special-slot hashes, keyed by slot.
    pub special: Vec<(SpecialSlot, [u8; 32])>,
    /// The code-slot page hashes, page 0 first.
    pub code_slots: Vec<[u8; 32]>,
}

impl CodeDirectory {
    /// Builds the ad-hoc directory for `identifier`: `CS_ADHOC`, SHA-256,
    /// 4096-byte pages, exec segment covering the whole code extent.
    #[must_use]
    pub fn adhoc(
        identifier: impl Into<String>,
        code_limit: u32,
        special: Vec<(SpecialSlot, [u8; 32])>,
        code_slots: Vec<[u8; 32]>,
    ) -> Self {
        CodeDirectory {
            identifier: identifier.into(),
            flags: CS_ADHOC,
            code_limit,
            exec_seg_limit: u64::from(code_limit),
            special,
            code_slots,
        }
    }

    /// Encodes the directory per the `0x20400` layout: the fixed header,
    /// the NUL-terminated identifier, the special-slot hashes in reverse
    /// slot order, then the code-slot hashes.
    ///
    /// # Panics
    ///
    /// When the encoded directory exceeds 4 GiB: the format carries
    /// 32-bit offsets and counts, and a directory that size is
    /// unreachable from the re-seal paths (the executable extent is
    /// validated first).
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let ident_bytes = self.identifier.as_bytes();
        let ident_len = ident_bytes.len() + 1; // NUL-terminated
        // The special-slot array covers positions −1…−max contiguously:
        // slots the directory does not carry (−4 top dir, −6 unused) are
        // zero-filled, exactly what real `codesign` emits when
        // entitlements (−5) or DER entitlements (−7) are present.
        let special_count = self
            .special
            .iter()
            .map(|(slot, _)| slot.slot())
            .max()
            .unwrap_or(0);
        let hash_offset = CD_HEADER_SIZE + ident_len + special_count as usize * 32;
        let length = hash_offset + self.code_slots.len() * 32;
        let fits = |value: usize, what: &'static str| {
            u32::try_from(value).unwrap_or_else(|_| panic!("{what} fits u32"))
        };

        let mut out = Vec::with_capacity(length);
        out.extend_from_slice(&crate::blob::CSMAGIC_CODEDIRECTORY.to_be_bytes());
        out.extend_from_slice(&fits(length, "directory length").to_be_bytes());
        out.extend_from_slice(&CD_VERSION.to_be_bytes());
        out.extend_from_slice(&self.flags.to_be_bytes());
        out.extend_from_slice(&fits(hash_offset, "hash offset").to_be_bytes());
        out.extend_from_slice(&fits(CD_HEADER_SIZE, "identifier offset").to_be_bytes()); // identOffset
        out.extend_from_slice(&fits(special_count as usize, "special slot count").to_be_bytes());
        out.extend_from_slice(&fits(self.code_slots.len(), "code slot count").to_be_bytes());
        out.extend_from_slice(&self.code_limit.to_be_bytes());
        out.push(32); // hashSize
        out.push(CS_HASHTYPE_SHA256);
        out.push(0); // platform
        out.push(PAGE_SIZE_LOG2);
        out.extend_from_slice(&0_u32.to_be_bytes()); // spare2
        out.extend_from_slice(&0_u32.to_be_bytes()); // scatterOffset
        out.extend_from_slice(&0_u32.to_be_bytes()); // teamOffset
        out.extend_from_slice(&0_u32.to_be_bytes()); // spare3
        out.extend_from_slice(&0_u64.to_be_bytes()); // codeLimit64
        out.extend_from_slice(&0_u64.to_be_bytes()); // execSegBase
        out.extend_from_slice(&self.exec_seg_limit.to_be_bytes());
        out.extend_from_slice(&CS_EXECSEG_MAIN_BINARY.to_be_bytes());
        debug_assert_eq!(out.len(), CD_HEADER_SIZE);

        out.extend_from_slice(ident_bytes);
        out.push(0);
        let zero = [0_u8; 32];
        // The special-slot hashes are stored in reverse slot order:
        // slot −nSpecialSlots sits right after the identifier, slot −1
        // sits immediately before the code-slot hashes at `hashOffset`.
        for position in 0..special_count {
            let slot_number = special_count - position;
            let hash = self
                .special
                .iter()
                .find(|(slot, _)| slot.slot() == slot_number)
                .map_or(zero, |(_, hash)| *hash);
            out.extend_from_slice(&hash);
        }
        for hash in &self.code_slots {
            out.extend_from_slice(hash);
        }
        debug_assert_eq!(out.len(), length);
        out
    }

    /// Parses an encoded `CodeDirectory` back into its fields. The hash
    /// slots are returned as raw digest bytes; the reverse-order special
    /// slots map back onto [`SpecialSlot`] by position (slot −(i+1)).
    /// Zero-filled or unknown positions (−4 top dir, −6 unused) parse as
    /// absent: only slots −1, −2, −3, −5 and −7 are interpreted.
    ///
    /// # Errors
    ///
    /// [`SignError::MalformedSignature`] when the header, offsets or
    /// slot extents overflow the blob.
    pub fn parse(bytes: &[u8]) -> SignResult<Self> {
        let bad = |detail: String| SignError::MalformedSignature { detail };
        let need = |offset: usize, size: usize| -> SignResult<()> {
            if offset + size > bytes.len() {
                return Err(bad(format!(
                    "code directory truncated: {offset}+{size} over {}",
                    bytes.len()
                )));
            }
            Ok(())
        };
        let read = |offset: usize| -> u32 {
            read_be32(bytes, offset).unwrap_or_else(|| unreachable!("bounds checked"))
        };
        need(0, CD_HEADER_SIZE)?;
        if read(0) != crate::blob::CSMAGIC_CODEDIRECTORY {
            return Err(bad(format!(
                "magic {:#010x} is not a code directory",
                read(0)
            )));
        }
        let length = read(4) as usize;
        if length != bytes.len() {
            return Err(bad(format!(
                "code directory length {length} does not cover {} bytes",
                bytes.len()
            )));
        }
        let _version = read(8);
        let flags = read(12);
        let hash_offset = read(16) as usize;
        let ident_offset = read(20) as usize;
        if ident_offset >= bytes.len() {
            return Err(bad(format!(
                "code directory identifier offset {ident_offset} runs past the {} bytes",
                bytes.len()
            )));
        }
        let special_count = read(24) as usize;
        let code_slots_count = read(28) as usize;
        let code_limit = read(32);
        let ident_end = ident_offset
            + bytes[ident_offset..]
                .iter()
                .position(|byte| *byte == 0)
                .ok_or_else(|| bad("identifier is not NUL-terminated".to_owned()))?;
        let identifier = String::from_utf8(bytes[ident_offset..ident_end].to_vec())
            .map_err(|error| bad(format!("identifier is not UTF-8: {error}")))?;
        let hash_size = bytes[36];
        if hash_size != 32 {
            return Err(bad(format!("hash size {hash_size} is not SHA-256")));
        }
        if hash_offset + code_slots_count * 32 > length {
            return Err(bad("code slots overflow the directory".to_owned()));
        }
        let special_base = ident_end + 1;
        if special_base + special_count * 32 > hash_offset {
            return Err(bad("special slots overflow the directory".to_owned()));
        }
        let mut special = Vec::with_capacity(special_count);
        for position in 0..special_count {
            // Reverse slot order: slot −nSpecialSlots first, slot −1 last.
            let slot_number = special_count - position;
            let Some(slot) = SpecialSlot::from_slot(u32::try_from(slot_number).map_err(|_| {
                bad("the special slot count exceeds the 32-bit numbering".to_owned())
            })?) else {
                continue; // −4 top dir / −6 unused: zero-filled, not carried
            };
            let offset = special_base + position * 32;
            let mut hash = [0_u8; 32];
            hash.copy_from_slice(&bytes[offset..offset + 32]);
            special.push((slot, hash));
        }
        // Return the hashes in carry order (slot −1 first), matching the
        // order callers build them in.
        special.sort_by_key(|(slot, _)| slot.slot());
        let mut code_slots = Vec::with_capacity(code_slots_count);
        for index in 0..code_slots_count {
            let offset = hash_offset + index * 32;
            let mut hash = [0_u8; 32];
            hash.copy_from_slice(&bytes[offset..offset + 32]);
            code_slots.push(hash);
        }
        Ok(CodeDirectory {
            identifier,
            flags,
            code_limit,
            exec_seg_limit: read_be64(bytes, 72)?,
            special,
            code_slots,
        })
    }
}

/// The SHA-256 page hashes of a code extent: 4096-byte pages, the final
/// partial page hashed over its own length (no zero padding), and no
/// pages past the code (docs/HM-13-SIGN.md §3.3).
#[must_use]
pub fn page_hashes(code: &[u8]) -> Vec<[u8; 32]> {
    let mut hashes = Vec::with_capacity(code.len().div_ceil(PAGE_SIZE));
    for page in code.chunks(PAGE_SIZE) {
        let digest = Sha256::digest(page);
        hashes.push(digest.into());
    }
    hashes
}

/// The SHA-256 digest of one special-slot payload.
#[must_use]
pub fn special_hash(payload: &[u8]) -> [u8; 32] {
    Sha256::digest(payload).into()
}

fn read_be64(bytes: &[u8], offset: usize) -> SignResult<u64> {
    let slice = bytes
        .get(offset..offset + 8)
        .ok_or_else(|| SignError::MalformedSignature {
            detail: format!("code directory truncated at {offset}"),
        })?;
    Ok(u64::from_be_bytes(slice.try_into().expect("8-byte slice")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_hashes_cover_page_boundaries_and_partial_pages() {
        let code = vec![7_u8; PAGE_SIZE + 1];
        let hashes = page_hashes(&code);
        assert_eq!(hashes.len(), 2, "one full page and one 1-byte page");
        assert_eq!(hashes[0], special_hash(&code[..PAGE_SIZE]));
        assert_eq!(hashes[1], special_hash(&code[PAGE_SIZE..]));
    }

    #[test]
    fn page_hashes_of_an_empty_code_extent_are_empty() {
        assert_eq!(page_hashes(&[]).len(), 0);
    }

    #[test]
    fn encode_then_parse_roundtrips_the_directory() {
        let directory = CodeDirectory::adhoc(
            "dev.elcoosp.hello",
            8192,
            vec![
                (SpecialSlot::Info, special_hash(b"info")),
                (SpecialSlot::Requirements, special_hash(b"req")),
                (SpecialSlot::Resources, special_hash(b"res")),
            ],
            page_hashes(&vec![1_u8; PAGE_SIZE * 2]),
        );
        let bytes = directory.encode();
        let parsed = CodeDirectory::parse(&bytes).expect("canonical encode parses");
        assert_eq!(parsed, directory);
        assert_eq!(parsed.identifier, "dev.elcoosp.hello");
        assert_eq!(parsed.flags, CS_ADHOC);
        assert_eq!(parsed.code_limit, 8192);
        assert_eq!(parsed.exec_seg_limit, 8192);
        assert_eq!(parsed.code_slots.len(), 2);
        assert_eq!(parsed.special.len(), 3);
    }

    #[test]
    fn parse_rejects_a_wrong_hash_size() {
        let mut bytes = CodeDirectory::adhoc("id", 10, Vec::new(), Vec::new()).encode();
        bytes[36] = 20;
        let error = CodeDirectory::parse(&bytes).expect_err("SHA-1-size directory is rejected");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0808");
    }

    #[test]
    fn parse_of_a_zero_special_slot_count_yields_no_hashes() {
        // Five special slots encoded: slots −4/−5 are not interpreted.
        let directory = CodeDirectory::adhoc("id", 10, Vec::new(), Vec::new());
        let bytes = directory.encode();
        let parsed = CodeDirectory::parse(&bytes).expect("parses");
        assert_eq!(parsed.special.len(), 0);
    }
}
