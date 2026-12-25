//! The plan-assigned sealing seam (HM-78 scope: "`Signer` trait with
//! `AdhocSigner`"): the identity payloads a seal covers, the
//! deterministic ad-hoc sealing of one executable image, and the verify
//! entry point with page-hash parity to the peregrine `pgr-verify`
//! semantics. The bundle-level [`crate::reseal::reseal`] is orchestration over
//! this seam: it renders `CodeResources`, builds the
//! [`SigningIdentity`] and hands the executable to the signer.

use sha2::{Digest, Sha256};

use crate::blob::{
    CSSLOT_CODEDIRECTORY, CSSLOT_DER_ENTITLEMENTS, CSSLOT_ENTITLEMENTS, CSSLOT_REQUIREMENTS,
    CSSLOT_SIGNATURESLOT, Slot, SuperBlob, empty_adhoc_wrapper,
};
use crate::code_directory::{CS_ADHOC, CS_RUNTIME, CodeDirectory, SpecialSlot, page_hashes};
use crate::embedded::{self, MachOImageInfo, SealMechanism};
use crate::error::{SignError, SignResult};
use crate::verify::VerifyReport;

/// The identity payloads one seal covers: the `CodeDirectory` identifier
/// plus the bytes hashed into the special slots (−1 `Info.plist`, −2
/// requirements, −3 `CodeResources`, −5 entitlements, −7 DER
/// entitlements) and the flag choice (`CS_ADHOC`, optionally
/// `CS_RUNTIME`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningIdentity {
    /// The bundle identifier (`CFBundleIdentifier`), the `CodeDirectory`
    /// identity.
    pub identifier: String,
    /// The `Info.plist` bytes (special slot −1).
    pub info_plist: Vec<u8>,
    /// The requirements-set blob bytes (special slot −2; the canonical
    /// empty set for an ad-hoc seal is [`crate::blob::empty_requirements`]).
    pub requirements: Vec<u8>,
    /// The `CodeResources` bytes (special slot −3); `None` seals a bare
    /// image whose directory carries no resources slot.
    pub code_resources: Option<Vec<u8>>,
    /// The entitlements blob bytes (special slot −5, slot type 5).
    pub entitlements: Option<Vec<u8>>,
    /// The DER entitlements bytes (special slot −7, slot type 7; bare
    /// DER, no blob header).
    pub der_entitlements: Option<Vec<u8>>,
    /// Whether the hardened-runtime flag (`CS_RUNTIME`) rides next to
    /// `CS_ADHOC`.
    pub runtime: bool,
}

impl SigningIdentity {
    /// The special-slot hashes of this identity, in slot order (−1
    /// first). The slots present decide the directory's
    /// `nSpecialSlots` (2, 3, 5 or 7 — the gaps −4/−6 are zero-filled by
    /// the encoder). A bare image without an Info.plist (empty
    /// `info_plist`) leaves slot −1 zero-filled, exactly as real
    /// `codesign` emits for a standalone executable.
    #[must_use]
    pub fn special_hashes(&self) -> Vec<(SpecialSlot, [u8; 32])> {
        let mut hashes = Vec::new();
        if !self.info_plist.is_empty() {
            hashes.push((
                SpecialSlot::Info,
                crate::code_directory::special_hash(&self.info_plist),
            ));
        }
        hashes.push((
            SpecialSlot::Requirements,
            crate::code_directory::special_hash(&self.requirements),
        ));
        if let Some(resources) = &self.code_resources {
            hashes.push((
                SpecialSlot::Resources,
                crate::code_directory::special_hash(resources),
            ));
        }
        if let Some(entitlements) = &self.entitlements {
            hashes.push((
                SpecialSlot::Entitlements,
                crate::code_directory::special_hash(entitlements),
            ));
        }
        if let Some(der) = &self.der_entitlements {
            // The parsed extent of the bare-DER slot runs to the next
            // slot's offset (the HM-78 convention: no length header of
            // its own), so the hash covers the bare bytes plus the
            // inter-slot alignment padding — exactly the bytes the
            // verifier re-hashes from the parsed slot extent.
            let mut extent = der.clone();
            let aligned = extent.len().div_ceil(8) * 8;
            extent.resize(aligned, 0);
            hashes.push((
                SpecialSlot::DerEntitlements,
                crate::code_directory::special_hash(&extent),
            ));
        }
        hashes
    }

    /// The `SuperBlob` slots of one seal: the encoded directory, the
    /// requirements set, the optional entitlement slots and the
    /// signature slot payload (the empty ad-hoc wrapper for
    /// [`AdhocSigner`], the real CMS wrapper for identity seals — never
    /// a signed timestamp in the ad-hoc case, A2).
    fn slots_with(&self, directory: &CodeDirectory, signature: &[u8]) -> SuperBlob {
        let mut slots = vec![
            Slot {
                kind: CSSLOT_CODEDIRECTORY,
                bytes: directory.encode(),
            },
            Slot {
                kind: CSSLOT_REQUIREMENTS,
                bytes: self.requirements.clone(),
            },
        ];
        if let Some(entitlements) = &self.entitlements {
            slots.push(Slot {
                kind: CSSLOT_ENTITLEMENTS,
                bytes: entitlements.clone(),
            });
        }
        if let Some(der) = &self.der_entitlements {
            slots.push(Slot {
                kind: CSSLOT_DER_ENTITLEMENTS,
                bytes: der.clone(),
            });
        }
        slots.push(Slot {
            kind: CSSLOT_SIGNATURESLOT,
            bytes: signature.to_vec(),
        });
        SuperBlob { slots }
    }

    /// The `SuperBlob` slots of one ad-hoc seal (the empty wrapper in
    /// the signature slot).
    fn slots(&self, directory: &CodeDirectory) -> SuperBlob {
        self.slots_with(directory, &empty_adhoc_wrapper())
    }

    /// The exact blob length [`Self::slots_with`] emits for a directory
    /// covering `code_len` bytes with a signature slot payload of
    /// `signature_len` bytes: the reserve the re-append path needs
    /// before the page hashes exist (the header edit carries `datasize`,
    /// so the size must be known first; the arithmetic mirrors
    /// `SuperBlob::emit` exactly — each slot start is aligned on the
    /// running total, never the slot length alone).
    fn reserve_len_with(&self, code_len: usize, signature_len: usize) -> usize {
        let ident_len = self.identifier.len() + 1; // NUL-terminated
        let special_count = self
            .special_hashes()
            .iter()
            .map(|(slot, _)| slot.slot())
            .max()
            .unwrap_or(0) as usize;
        let n_code = code_len.div_ceil(crate::code_directory::PAGE_SIZE);
        let cd_len =
            crate::code_directory::CD_HEADER_SIZE + ident_len + special_count * 32 + n_code * 32;
        let align8 = |len: usize| len.div_ceil(8) * 8;
        let mut slot_lens = vec![cd_len, self.requirements.len()];
        if let Some(entitlements) = &self.entitlements {
            slot_lens.push(entitlements.len());
        }
        if let Some(der) = &self.der_entitlements {
            slot_lens.push(der.len());
        }
        slot_lens.push(signature_len);
        let mut total = 12 + 8 * slot_lens.len();
        for len in slot_lens {
            total = align8(total) + len;
        }
        // The container total is 8-aligned (SuperBlob::emit pads the
        // trailing bytes to the boundary); the reserve mirrors that pad
        // or the re-append copy overruns the reservation by up to 7.
        align8(total)
    }

    /// The exact blob length [`Self::slots`] emits (the ad-hoc seal).
    fn reserve_len(&self, code_len: usize) -> usize {
        self.reserve_len_with(code_len, empty_adhoc_wrapper().len())
    }
}

/// What one seal produced: the sealed bytes, how the blob was written,
/// the digests for the journal and the post-seal image shape (present
/// for Mach-O images; `None` for fixture-shaped bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SealedImage {
    /// The sealed executable bytes.
    pub sealed: Vec<u8>,
    /// The post-seal Mach-O shape, when the image is one.
    pub image_info: Option<MachOImageInfo>,
    /// How the blob was written.
    pub mechanism: SealMechanism,
    /// The SHA-256 hex digest of the emitted `SuperBlob`.
    pub blob_sha256: String,
    /// The number of code-slot page hashes.
    pub code_slots: u32,
    /// The number of special-slot hashes carried.
    pub special_slots: u32,
}

/// The sealing seam the plan assigns to `hbr-sign` (HM-78): seal one
/// executable image with an identity, and verify a sealed image's
/// page-hash semantics.
pub trait Signer {
    /// Seals `executable` with `identity`. A Mach-O execute-family image
    /// takes the strip → re-append path (fresh `LC_CODE_SIGNATURE`,
    /// resized `__LINKEDIT`) or the in-place patch when the declared
    /// region fits; any other bytes take the HM-13 fixture-append path.
    ///
    /// # Errors
    ///
    /// [`SignError::MachOEdit`] when the image cannot be edited,
    /// [`SignError::MalformedSignature`] when an existing signature does
    /// not parse, [`SignError::BlobSpaceExhausted`] when the extent
    /// overflows.
    fn seal(&self, executable: &[u8], identity: &SigningIdentity) -> SignResult<SealedImage>;

    /// Verifies the page-hash semantics of a sealed executable image
    /// (A4): every code page and every special slot whose payload the
    /// blob carries is re-hashed and compared.
    ///
    /// # Errors
    ///
    /// [`SignError::MalformedSignature`] when the seal does not parse.
    fn verify(&self, executable: &[u8]) -> SignResult<VerifyReport> {
        crate::verify::verify_image(executable)
    }
}

/// The ad-hoc signer: deterministic, timestamp-free, zero tool
/// invocations. All sealing is `CS_ADHOC` (optionally `CS_RUNTIME`) with
/// SHA-256 page and special slots.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdhocSigner;

impl Signer for AdhocSigner {
    fn seal(&self, executable: &[u8], identity: &SigningIdentity) -> SignResult<SealedImage> {
        let Some(shape) = embedded::image_shape(executable)? else {
            return Self::seal_fixture(executable, identity);
        };
        if let Some(signature) = shape.signature {
            // A declared region: the code extent is [0, dataoff) over the
            // unmodified image; when the fresh blob fits the reservation
            // the seal patches in place, otherwise it strips and
            // re-appends (HM-78's "strip and re-append").
            let code_hashes = page_hashes(&executable[..signature.dataoff as usize]);
            let directory = Self::directory(identity, signature.dataoff, code_hashes);
            let blob = identity.slots(&directory).emit();
            if blob.len() <= signature.datasize as usize {
                let region = crate::embedded::CodeRegion {
                    code_len: signature.dataoff,
                    stripped: None,
                    mechanism: SealMechanism::Patched {
                        dataoff: signature.dataoff,
                        datasize: signature.datasize,
                    },
                };
                let sealed = embedded::compose(&region, executable, &blob)?;
                return Ok(Self::report(
                    sealed,
                    None,
                    region.mechanism,
                    &blob,
                    &directory,
                ));
            }
            let stripped = embedded::strip_signature(executable)?;
            return Self::seal_by_append(&stripped, identity);
        }
        if shape.execute_family {
            return Self::seal_by_append(executable, identity);
        }
        Self::seal_fixture(executable, identity)
    }

    fn verify(&self, executable: &[u8]) -> SignResult<VerifyReport> {
        crate::verify::verify_image(executable)
    }
}

impl AdhocSigner {
    /// Builds the ad-hoc directory for a code extent: `CS_ADHOC` (plus
    /// `CS_RUNTIME` when the identity asks for it), SHA-256, 4096-byte
    /// pages, the identity's special slots.
    fn directory(
        identity: &SigningIdentity,
        code_limit: u32,
        code_hashes: Vec<[u8; 32]>,
    ) -> CodeDirectory {
        let mut directory = CodeDirectory::adhoc(
            identity.identifier.clone(),
            code_limit,
            identity.special_hashes(),
            code_hashes,
        );
        if identity.runtime {
            directory.flags |= CS_RUNTIME;
        }
        directory
    }

    /// The re-append seal: the exact blob length is reserved first (the
    /// header edit carries `datasize` before the page hashes exist), a
    /// placeholder blob fixes the image shape, and the real blob is
    /// written over the placeholder — same length, so the load command
    /// and the `__LINKEDIT` resize stay exact. The code slots hash the
    /// edited bytes: the inserted load command is part of the hashed
    /// extent, exactly as real `codesign` hashes the edited header.
    fn seal_by_append(executable: &[u8], identity: &SigningIdentity) -> SignResult<SealedImage> {
        let dataoff = embedded::narrow(executable.len())?;
        let reserve = identity.reserve_len(executable.len());
        let placeholder = vec![0_u8; reserve];
        let mut sealed = embedded::append_signature(executable, &placeholder)?;
        let code_hashes = page_hashes(&sealed[..dataoff as usize]);
        let directory = Self::directory(identity, dataoff, code_hashes);
        let blob = identity.slots(&directory).emit();
        if blob.len() != reserve {
            return Err(SignError::MachOEdit {
                detail: format!(
                    "the reserved blob length {reserve} does not match the emitted blob \
                     length {}",
                    blob.len()
                ),
            });
        }
        let start = dataoff as usize;
        sealed[start..start + reserve].copy_from_slice(&blob);
        let info = embedded::image_info(&sealed)?;
        Ok(Self::report(
            sealed,
            Some(info),
            SealMechanism::ReAppended,
            &blob,
            &directory,
        ))
    }

    /// The HM-13 fixture path: non-Mach-O (or object-file) bytes keep
    /// the trailing-blob append, no load-command edit.
    fn seal_fixture(executable: &[u8], identity: &SigningIdentity) -> SignResult<SealedImage> {
        let region = embedded::resolve(executable)?;
        let code_hashes = page_hashes(&executable[..region.code_len as usize]);
        let directory = Self::directory(identity, region.code_len, code_hashes);
        let blob = identity.slots(&directory).emit();
        let sealed = embedded::compose(&region, executable, &blob)?;
        Ok(Self::report(
            sealed,
            None,
            region.mechanism,
            &blob,
            &directory,
        ))
    }

    /// Assembles the report from the sealed bytes and the directory.
    fn report(
        sealed: Vec<u8>,
        image_info: Option<MachOImageInfo>,
        mechanism: SealMechanism,
        blob: &[u8],
        directory: &CodeDirectory,
    ) -> SealedImage {
        SealedImage {
            blob_sha256: crate::hex(&Sha256::digest(blob)),
            code_slots: embedded::narrow(directory.code_slots.len())
                .expect("code slot count fits u32"),
            special_slots: embedded::narrow(directory.special.len())
                .expect("special slot count fits u32"),
            sealed,
            image_info,
            mechanism,
        }
    }
}

/// The identity signer (HM-80 scope: "CMS signature with optional RFC
/// 3161 timestamp; hardened runtime flags"): seals with a real
/// [`crate::identity::CodeSignIdentity`] instead of the ad-hoc flag.
/// The signature slot carries the CMS `BlobWrapper` (never the empty
/// ad-hoc wrapper), the directory drops `CS_ADHOC`, and the signing
/// time rides the clock seam (injected in tests, wall clock otherwise).
pub struct IdentitySigner {
    /// The loaded identity (chain + key).
    identity: crate::identity::CodeSignIdentity,
    /// The signing-time clock (A4: two builds differ in the CMS
    /// signing-time; tests inject fixed clocks).
    clock: Box<dyn Fn() -> u64 + Send + Sync>,
    /// The RFC 3161 timestamp transport (the explicit network edge the
    /// caller wires; `None` seals without a timestamp).
    timestamp_transport: Option<Box<crate::timestamp::TimestampTransport>>,
}

impl std::fmt::Debug for IdentitySigner {
    /// Never renders the identity's key (A5).
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IdentitySigner")
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl IdentitySigner {
    /// Builds an identity signer over the wall clock.
    #[must_use]
    pub fn new(identity: crate::identity::CodeSignIdentity) -> Self {
        Self {
            identity,
            clock: Box::new(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            }),
            timestamp_transport: None,
        }
    }

    /// Builds an identity signer over an injected clock (the A4 diff
    /// test drives two fixed instants).
    #[must_use]
    pub fn with_clock(
        identity: crate::identity::CodeSignIdentity,
        clock: Box<dyn Fn() -> u64 + Send + Sync>,
    ) -> Self {
        Self {
            identity,
            clock,
            timestamp_transport: None,
        }
    }

    /// Builds an identity signer that timestamps every seal through
    /// `transport` (the explicit network edge: the transport posts the
    /// DER `TimeStampReq` to the authority and returns the DER
    /// `TimeStampResp`; the crate never opens a socket itself). The
    /// transport is invoked at most once per seal — the length-settling
    /// re-seal loop reuses the token (the code extent is stable across
    /// the iterations, so the imprint is too).
    #[must_use]
    pub fn with_timestamp_transport(
        identity: crate::identity::CodeSignIdentity,
        transport: Box<crate::timestamp::TimestampTransport>,
    ) -> Self {
        Self {
            identity,
            clock: Box::new(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_secs()
            }),
            timestamp_transport: Some(transport),
        }
    }

    /// Builds the identity directory: the ad-hoc shape minus `CS_ADHOC`
    /// (an identity seal is never ad-hoc), plus `CS_RUNTIME` when the
    /// identity asks for it (the hardened-runtime flag, HM-80 scope).
    fn directory(
        identity: &SigningIdentity,
        code_limit: u32,
        code_hashes: Vec<[u8; 32]>,
    ) -> CodeDirectory {
        let mut directory = CodeDirectory::adhoc(
            identity.identifier.clone(),
            code_limit,
            identity.special_hashes(),
            code_hashes,
        );
        directory.flags &= !CS_ADHOC;
        if identity.runtime {
            directory.flags |= CS_RUNTIME;
        }
        directory
    }

    /// The fixture path: non-Mach-O bytes compose freely, the CMS slot
    /// is built over the real directory (no length reservation).
    fn seal_fixture(
        &self,
        executable: &[u8],
        signing: &SigningIdentity,
    ) -> SignResult<SealedImage> {
        let region = embedded::resolve(executable)?;
        let code_hashes = page_hashes(&executable[..region.code_len as usize]);
        let directory = Self::directory(signing, region.code_len, code_hashes);
        let mut memo = None;
        let cms_slot = self.cms_slot_for(&directory, &mut memo)?;
        let blob = signing.slots_with(&directory, &cms_slot).emit();
        let sealed = embedded::compose(&region, executable, &blob)?;
        Ok(Self::report(
            sealed,
            None,
            region.mechanism,
            &blob,
            &directory,
        ))
    }

    /// The re-append path with the CMS length settled: the CMS length
    /// does not depend on the code hashes (only on the identity, the
    /// 32-byte digest shape and the signing time), but the code hashes
    /// depend on the reserved length through the load-command edit — the
    /// loop re-seals at the settled length until the emitted wrapper
    /// matches the reservation exactly (RSA settles in one pass; ECDSA's
    /// DER signature length may wobble a few bytes).
    fn seal_by_append(
        &self,
        executable: &[u8],
        signing: &SigningIdentity,
        cms_slot_len: usize,
    ) -> SignResult<SealedImage> {
        let mut slot_len = cms_slot_len;
        let mut memo = None;
        for _ in 0..8 {
            let dataoff = embedded::narrow(executable.len())?;
            let reserve = signing.reserve_len_with(executable.len(), slot_len);
            let placeholder = vec![0_u8; reserve];
            let mut sealed = embedded::append_signature(executable, &placeholder)?;
            let code_hashes = page_hashes(&sealed[..dataoff as usize]);
            let directory = Self::directory(signing, dataoff, code_hashes);
            let cms_slot = self.cms_slot_for(&directory, &mut memo)?;
            if cms_slot.len() == slot_len {
                let blob = signing.slots_with(&directory, &cms_slot).emit();
                if blob.len() != reserve {
                    return Err(SignError::MachOEdit {
                        detail: format!(
                            "the reserved blob length {reserve} does not match the emitted blob \
                             length {}",
                            blob.len()
                        ),
                    });
                }
                let start = dataoff as usize;
                sealed[start..start + reserve].copy_from_slice(&blob);
                let info = embedded::image_info(&sealed)?;
                return Ok(Self::report(
                    sealed,
                    Some(info),
                    SealMechanism::ReAppended,
                    &directory.encode(),
                    &directory,
                ));
            }
            slot_len = cms_slot.len();
        }
        Err(SignError::BlobSpaceExhausted {
            detail: "the CMS slot length did not settle within the re-seal iteration budget"
                .to_owned(),
        })
    }

    /// The CMS slot for one directory (the fixed-point helper above;
    /// the memo holds the timestamped slot for a digest the transport
    /// already served — the re-seal loop hits it on every iteration
    /// after the first, so the TSA sees exactly one request per seal).
    fn cms_slot_for(
        &self,
        directory: &CodeDirectory,
        memo: &mut Option<([u8; 32], Vec<u8>)>,
    ) -> SignResult<Vec<u8>> {
        let directory_bytes = directory.encode();
        let digest: [u8; 32] = Sha256::digest(&directory_bytes).into();
        if let Some((memoized_digest, slot)) = memo
            && *memoized_digest == digest
        {
            return Ok(slot.clone());
        }
        let signing_time = (self.clock)();
        let cms = crate::cms::emit_cms(&self.identity, &digest, signing_time)?;
        let slot = if let Some(transport) = &self.timestamp_transport {
            // The explicit network edge: imprint = SHA-256 of the CMS
            // signature value (what the authority timestamps); the token
            // rides the unsigned attribute of the re-emitted CMS and the
            // signature bytes stay identical across that re-emission
            // (unsigned attributes never enter the signature).
            let signature = crate::cms::cms_signature_value(&cms)?;
            let imprint = crate::timestamp::signature_imprint(&signature);
            let nonce = signing_time;
            let request = crate::timestamp::timestamp_request(&imprint, nonce)?;
            let response = transport(&request)?;
            let token = crate::timestamp::timestamp_response(&response, &imprint)?;
            let timestamped =
                crate::cms::emit_cms_with(&self.identity, &digest, signing_time, Some(&token))?;
            crate::cms::blob_wrapper(&timestamped)
        } else {
            crate::cms::blob_wrapper(&cms)
        };
        *memo = Some((digest, slot.clone()));
        Ok(slot)
    }

    /// Assembles the report from the sealed bytes and the directory.
    fn report(
        sealed: Vec<u8>,
        image_info: Option<MachOImageInfo>,
        mechanism: SealMechanism,
        blob: &[u8],
        directory: &CodeDirectory,
    ) -> SealedImage {
        SealedImage {
            blob_sha256: crate::hex(&Sha256::digest(blob)),
            code_slots: embedded::narrow(directory.code_slots.len())
                .expect("code slot count fits u32"),
            special_slots: embedded::narrow(directory.special.len())
                .expect("special slot count fits u32"),
            sealed,
            image_info,
            mechanism,
        }
    }
}

impl Signer for IdentitySigner {
    fn seal(&self, executable: &[u8], identity: &SigningIdentity) -> SignResult<SealedImage> {
        let Some(shape) = embedded::image_shape(executable)? else {
            // Not a Mach-O image: the HM-13 fixture path, the CMS slot
            // built over the real directory.
            return self.seal_fixture(executable, identity);
        };
        if let Some(signature) = shape.signature {
            // A declared region: the code extent is [0, dataoff) over
            // the unmodified image; when the settled CMS fits the
            // reservation the seal patches in place, otherwise it strips
            // and re-appends (the HM-78 semantics with the CMS length in
            // the reserve).
            let code_hashes = page_hashes(&executable[..signature.dataoff as usize]);
            let directory = Self::directory(identity, signature.dataoff, code_hashes);
            let mut memo = None;
            let settled = self.cms_slot_for(&directory, &mut memo)?;
            if settled.len() <= signature.datasize as usize {
                let blob = identity.slots_with(&directory, &settled).emit();
                let region = crate::embedded::CodeRegion {
                    code_len: signature.dataoff,
                    stripped: None,
                    mechanism: SealMechanism::Patched {
                        dataoff: signature.dataoff,
                        datasize: signature.datasize,
                    },
                };
                let sealed = embedded::compose(&region, executable, &blob)?;
                return Ok(Self::report(
                    sealed,
                    None,
                    region.mechanism,
                    &blob,
                    &directory,
                ));
            }
            let stripped = embedded::strip_signature(executable)?;
            return self.seal_by_append(&stripped, identity, settled.len());
        }
        if shape.execute_family {
            return self.seal_by_append(executable, identity, self.cms_slot_estimate());
        }
        self.seal_fixture(executable, identity)
    }

    fn verify(&self, executable: &[u8]) -> SignResult<crate::verify::VerifyReport> {
        crate::verify::verify_image(executable)
    }
}

impl IdentitySigner {
    /// The CMS slot length estimate (a CMS over a zero digest: the real
    /// digest has the same 32-byte shape, so the estimate is exact up to
    /// the ECDSA signature-length wobble).
    fn cms_slot_estimate(&self) -> usize {
        let zero_digest = [0_u8; 32];
        let Ok(cms) = crate::cms::emit_cms(&self.identity, &zero_digest, (self.clock)()) else {
            return 0;
        };
        crate::cms::blob_wrapper(&cms).len()
    }
}
