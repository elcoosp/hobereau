//! The Code Signing blob primitives (docs/HM-13-SIGN.md §3.1): the
//! `CS_SuperBlob` container, its slot index, the empty requirements set
//! and the empty ad-hoc CMS wrapper. Parsing is strict — every length
//! must stay inside the enclosing bytes — so a malformed trailing
//! signature fails closed with `HBR-0808` instead of being silently
//! accepted.

use crate::error::{SignError, SignResult};

/// `CSMAGIC_EMBEDDED_SIGNATURE`: the embedded `SuperBlob` magic
/// (Apple `cs_blobs.h`). `0xfade0b0b` is the *detached* signature magic;
/// HM-78 A1's T3 pin (`codesign --verify --strict` accepts) requires the
/// embedded magic the real verifier looks for.
pub const CSMAGIC_EMBEDDED_SIGNATURE: u32 = 0xFADE_0CC0;
/// `CSMAGIC_CODEDIRECTORY`: the `CodeDirectory` blob magic.
pub const CSMAGIC_CODEDIRECTORY: u32 = 0xFADE_0C02;
/// `CSMAGIC_REQUIREMENTS`: the requirements-set blob magic.
pub const CSMAGIC_REQUIREMENTS: u32 = 0xFADE_0C01;
/// `CSMAGIC_BLOBWRAPPER`: the CMS wrapper blob magic (empty for ad-hoc).
pub const CSMAGIC_BLOBWRAPPER: u32 = 0xFADE_0B01;
/// `CSMAGIC_EMBEDDED_ENTITLEMENTS`: the entitlements blob magic
/// (`0xfade7171`, Apple `cs_blobs.h`).
pub const CSMAGIC_EMBEDDED_ENTITLEMENTS: u32 = 0xFADE_7171;

/// `CSSLOT_CODEDIRECTORY`: the `CodeDirectory` slot type.
pub const CSSLOT_CODEDIRECTORY: u32 = 0x0000_0000;
/// `CSSLOT_REQUIREMENTS`: the requirements slot type.
pub const CSSLOT_REQUIREMENTS: u32 = 0x0000_0002;
/// `CSSLOT_ENTITLEMENTS`: the entitlements slot type (HM-78 scope).
pub const CSSLOT_ENTITLEMENTS: u32 = 0x0000_0005;
/// `CSSLOT_DER_ENTITLEMENTS`: the DER entitlements slot type (HM-78
/// scope; the payload is bare DER with no blob header).
pub const CSSLOT_DER_ENTITLEMENTS: u32 = 0x0000_0007;
/// `CSSLOT_SIGNATURESLOT`: the CMS signature slot type.
pub const CSSLOT_SIGNATURESLOT: u32 = 0x0001_0000;

/// The `SuperBlob` header (magic + length + slot count), in bytes.
const SUPERBLOB_HEADER: usize = 12;
/// One slot-index entry (type + offset), in bytes.
const INDEX_ENTRY: usize = 8;
/// The minimum blob header (magic + length), in bytes.
const BLOB_HEADER: usize = 8;
/// Slot payloads are aligned to 8 bytes inside the emitted `SuperBlob`
/// (docs/HM-13-SIGN.md §3.1); the padding bytes belong to no slot.
const SLOT_ALIGN: usize = 8;

/// One parsed `SuperBlob` slot: its type code and payload bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    /// The slot type (`CSSLOT_*`).
    pub kind: u32,
    /// The slot payload, exactly as long as its own length header.
    pub bytes: Vec<u8>,
}

/// A parsed embedded `CS_SuperBlob`: the Code Signing container that
/// carries the `CodeDirectory`, the requirements set and the (empty) CMS
/// wrapper of an ad-hoc signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SuperBlob {
    /// The slots, in ascending type order (the canonical index order).
    pub slots: Vec<Slot>,
}

impl SuperBlob {
    /// Parses `bytes` as an embedded `SuperBlob`. Every slot offset and
    /// length must land inside `bytes`; a truncated container, a bad
    /// magic or an unsorted index is [`SignError::MalformedSignature`].
    ///
    /// # Errors
    ///
    /// [`SignError::MalformedSignature`] when the container does not
    /// parse fully and consistently.
    ///
    /// # Panics
    ///
    /// Never: the only `expect` guards a 4-byte slice whose existence the
    /// preceding `get` already proved.
    pub fn parse(bytes: &[u8]) -> SignResult<Self> {
        let bad = |detail: String| SignError::MalformedSignature { detail };
        let read_u32 = |offset: usize| -> SignResult<u32> {
            Ok(u32::from_be_bytes(
                bytes
                    .get(offset..offset + 4)
                    .ok_or_else(|| bad(format!("superblob truncated at offset {offset}")))?
                    .try_into()
                    .expect("4-byte slice"),
            ))
        };
        if read_u32(0)? != CSMAGIC_EMBEDDED_SIGNATURE {
            return Err(bad(format!(
                "magic {:#010x} is not an embedded signature",
                read_u32(0)?
            )));
        }
        let length = read_u32(4)? as usize;
        if length != bytes.len() {
            return Err(bad(format!(
                "superblob length {length} does not cover the {bytes_len} trailing bytes",
                bytes_len = bytes.len()
            )));
        }
        let count = read_u32(8)? as usize;
        if SUPERBLOB_HEADER + count * INDEX_ENTRY > length {
            return Err(bad(format!("slot index of {count} entries overflows")));
        }
        let mut slots = Vec::with_capacity(count);
        let mut previous_kind = 0_u32;
        for entry in 0..count {
            let index = SUPERBLOB_HEADER + entry * INDEX_ENTRY;
            let kind = read_u32(index)?;
            if kind <= previous_kind && entry > 0 {
                return Err(bad(format!("slot index is not ascending at {kind:#010x}")));
            }
            previous_kind = kind;
            let offset = read_u32(index + 4)? as usize;
            if offset + BLOB_HEADER > length {
                return Err(bad(format!("slot {kind:#010x} offset {offset} overflows")));
            }
            let slot_magic = read_u32(offset)?;
            let expected_magic = match kind {
                CSSLOT_CODEDIRECTORY => CSMAGIC_CODEDIRECTORY,
                CSSLOT_REQUIREMENTS => CSMAGIC_REQUIREMENTS,
                CSSLOT_ENTITLEMENTS => CSMAGIC_EMBEDDED_ENTITLEMENTS,
                // The DER entitlements payload is bare DER (an ASN.1
                // SEQUENCE) with no blob header of its own; its extent is
                // derived below from the next slot's offset.
                CSSLOT_DER_ENTITLEMENTS => slot_magic,
                CSSLOT_SIGNATURESLOT => CSMAGIC_BLOBWRAPPER,
                other => {
                    return Err(bad(format!("slot type {other:#010x} is not carried")));
                }
            };
            if kind != CSSLOT_DER_ENTITLEMENTS && slot_magic != expected_magic {
                return Err(bad(format!(
                    "slot {kind:#010x} carries magic {slot_magic:#010x}, expected \
                     {expected_magic:#010x}"
                )));
            }
            if kind == CSSLOT_DER_ENTITLEMENTS {
                // Bare DER: the extent runs to the next slot (or the end
                // of the container). The inter-slot padding it may
                // include is part of the hashed extent, exactly as the
                // re-seal hashed it.
                let end = if entry + 1 < count {
                    read_u32(index + INDEX_ENTRY + 4)? as usize
                } else {
                    length
                };
                if end <= offset || end > length {
                    return Err(bad(format!(
                        "slot {kind:#010x} extent [{offset}, {end}) is empty or overflows"
                    )));
                }
                slots.push(Slot {
                    kind,
                    bytes: bytes[offset..end].to_vec(),
                });
                continue;
            }
            let slot_length = read_u32(offset + 4)? as usize;
            if slot_length < BLOB_HEADER || offset + slot_length > length {
                return Err(bad(format!(
                    "slot {kind:#010x} length {slot_length} overflows at offset {offset}"
                )));
            }
            slots.push(Slot {
                kind,
                bytes: bytes[offset..offset + slot_length].to_vec(),
            });
        }
        Ok(SuperBlob { slots })
    }

    /// The payload of the slot of `kind`, when present.
    #[must_use]
    pub fn slot(&self, kind: u32) -> Option<&[u8]> {
        self.slots
            .iter()
            .find(|slot| slot.kind == kind)
            .map(|slot| slot.bytes.as_slice())
    }

    /// Emits the canonical `SuperBlob`: a 12-byte header, the ascending
    /// slot index, and the slot payloads in type order, each starting on
    /// an 8-byte boundary (zero padding between slots, never inside a
    /// slot). The container total is 8-aligned as well — the trailing
    /// padding belongs to no slot, and the trailing-blob resolver scans
    /// for the container magic in 4-byte steps expecting the declared
    /// length to reach EOF exactly, so an unaligned total would hide the
    /// signature from `embedded::resolve` (the ad-hoc wrapper is 8 bytes
    /// and always landed on the boundary; a real CMS wrapper does not).
    /// The emitted bytes are exactly `length` long.
    ///
    /// # Panics
    ///
    /// When the container exceeds 4 GiB: the Code Signing format carries
    /// 32-bit lengths, and a container that size is unreachable from the
    /// re-seal paths (the executable extent is validated first).
    #[must_use]
    pub fn emit(&self) -> Vec<u8> {
        let mut slots = self.slots.clone();
        slots.sort_by_key(|slot| slot.kind);
        let count = slots.len();
        let mut offsets = Vec::with_capacity(count);
        let mut length = SUPERBLOB_HEADER + count * INDEX_ENTRY;
        for slot in &slots {
            length = align_up(length, SLOT_ALIGN);
            offsets.push(length);
            length += slot.bytes.len();
        }
        // The container total lands on the 8-byte boundary too (see the
        // doc comment): the trailing padding belongs to no slot, and the
        // resolver's backwards scan needs the declared length to hit EOF
        // on a 4-byte-step candidate.
        length = align_up(length, SLOT_ALIGN);
        let mut out = Vec::with_capacity(length);
        out.extend_from_slice(&CSMAGIC_EMBEDDED_SIGNATURE.to_be_bytes());
        out.extend_from_slice(
            &u32::try_from(length)
                .expect("container fits u32")
                .to_be_bytes(),
        );
        out.extend_from_slice(
            &u32::try_from(count)
                .expect("slot count fits u32")
                .to_be_bytes(),
        );
        for (slot, offset) in slots.iter().zip(&offsets) {
            out.extend_from_slice(&slot.kind.to_be_bytes());
            out.extend_from_slice(
                &u32::try_from(*offset)
                    .expect("slot offset fits u32")
                    .to_be_bytes(),
            );
        }
        for (slot, offset) in slots.iter().zip(&offsets) {
            while out.len() < *offset {
                out.push(0);
            }
            out.extend_from_slice(&slot.bytes);
        }
        // The trailing pad to the 8-byte container boundary (belongs to
        // no slot).
        out.resize(length, 0);
        debug_assert_eq!(out.len(), length);
        out
    }
}

/// Builds the empty requirements set (`CSMAGIC_REQUIREMENTS`, count 0):
/// exactly what real `codesign` emits for an ad-hoc signature without
/// designated requirements.
#[must_use]
pub fn empty_requirements() -> Vec<u8> {
    let mut out = Vec::with_capacity(12);
    out.extend_from_slice(&CSMAGIC_REQUIREMENTS.to_be_bytes());
    out.extend_from_slice(&12_u32.to_be_bytes());
    out.extend_from_slice(&0_u32.to_be_bytes());
    out
}

/// Builds the empty CMS wrapper of an ad-hoc signature
/// (`CSMAGIC_BLOBWRAPPER`, length 8).
#[must_use]
pub fn empty_adhoc_wrapper() -> Vec<u8> {
    let mut out = Vec::with_capacity(8);
    out.extend_from_slice(&CSMAGIC_BLOBWRAPPER.to_be_bytes());
    out.extend_from_slice(&8_u32.to_be_bytes());
    out
}

/// Reads a big-endian `u32` at `offset` of a `SuperBlob`-shaped byte
/// slice; `None` past the end. Blob fields are big-endian per the Code
/// Signing format (contrast: the `Mach-O` header itself is little-endian).
pub(crate) fn read_be32(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes(slice.try_into().expect("4-byte slice")))
}

/// Rounds `value` up to the next multiple of `align` (align > 0).
pub(crate) const fn align_up(value: usize, align: usize) -> usize {
    match value % align {
        0 => value,
        remainder => value + (align - remainder),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_requirements_is_exactly_twelve_bytes() {
        let blob = empty_requirements();
        assert_eq!(blob.len(), 12);
        assert_eq!(read_be32(&blob, 0), Some(CSMAGIC_REQUIREMENTS));
        assert_eq!(read_be32(&blob, 4), Some(12));
        assert_eq!(read_be32(&blob, 8), Some(0));
    }

    #[test]
    fn empty_adhoc_wrapper_is_exactly_eight_bytes() {
        let blob = empty_adhoc_wrapper();
        assert_eq!(blob.len(), 8);
        assert_eq!(read_be32(&blob, 0), Some(CSMAGIC_BLOBWRAPPER));
        assert_eq!(read_be32(&blob, 4), Some(8));
    }

    #[test]
    fn superblob_emit_then_parse_roundtrips() {
        let mut code_directory = vec![0; 100];
        code_directory[0..4].copy_from_slice(&CSMAGIC_CODEDIRECTORY.to_be_bytes());
        code_directory[4..8].copy_from_slice(&100_u32.to_be_bytes());
        let superblob = SuperBlob {
            slots: vec![
                Slot {
                    kind: CSSLOT_CODEDIRECTORY,
                    bytes: code_directory,
                },
                Slot {
                    kind: CSSLOT_REQUIREMENTS,
                    bytes: empty_requirements(),
                },
                Slot {
                    kind: CSSLOT_SIGNATURESLOT,
                    bytes: empty_adhoc_wrapper(),
                },
            ],
        };
        let bytes = superblob.emit();
        assert_eq!(bytes.len() % SLOT_ALIGN, 0);
        let parsed = SuperBlob::parse(&bytes).expect("canonical emit parses");
        assert_eq!(parsed, superblob);
        assert_eq!(
            parsed.slot(CSSLOT_CODEDIRECTORY).map(<[u8]>::len),
            Some(100)
        );
    }

    #[test]
    fn parse_rejects_a_truncated_container() {
        let bytes = superblob_emit();
        let error = SuperBlob::parse(&bytes[..bytes.len() - 1])
            .expect_err("a one-byte-short container is malformed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0808");
    }

    #[test]
    fn parse_rejects_a_length_mismatch() {
        let mut bytes = superblob_emit();
        bytes[4] = 0xFF;
        let error = SuperBlob::parse(&bytes).expect_err("a lying length is malformed");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0808");
    }

    fn superblob_emit() -> Vec<u8> {
        SuperBlob {
            slots: vec![Slot {
                kind: CSSLOT_CODEDIRECTORY,
                bytes: empty_requirements(),
            }],
        }
        .emit()
    }
}
