//! The flat .pkg builder (HM-86 slice b): the xar container, the
//! Distribution XML, the cpio payload and the Bom assembled in Rust so
//! identical payloads yield identical bytes — sorted members, fixed
//! timestamps and ownership, stored-deflate wrappers, SHA-256
//! checksums — plus the Developer ID Installer signing that rides the
//! `hbr-sign` CMS seam with file-loaded identities (no Keychain).
//!
//! Plan pins, quoted verbatim from `milestones/HM-86.md`:
//!
//! > **A2** "A flat .pkg built in Rust is accepted by pkgutil
//! > --check-signature and installer (T3)."
//!
//! > **A4** "pkg signing uses the signer abstraction and needs no
//! > Keychain with file identities."
//!
//! The `pkgutil`/`installer` acceptance is the macOS T3 lane; the T2
//! pins prove the bytes deterministic and the parse-back exact, and the
//! signing closed loop (CMS emission over the compressed-TOC digest,
//! verification through `hbr_sign::verify_cms`) runs everywhere. The
//! xar header (28 bytes, big-endian: magic, size, version, compressed
//! and uncompressed TOC lengths, checksum-algorithm id — `3` names
//! SHA-256) and the "the signature covers the TOC checksum of the
//! compressed TOC" contract follow the format the xar tooling
//! documents.

use std::fmt::Write as _;
use std::path::Path;

use der::Encode as _;
use hbr_sign::cms::{emit_cms, verify_cms};
use hbr_sign::identity::CodeSignIdentity;
use sha2::{Digest as _, Sha256};

use crate::bom::{BomRecord, build_bom, parse_bom};
use crate::cpio::{CpioEntry, gzip_stored_inflate, parse_cpio, render_cpio_gzip};
use crate::error::{DistError, DistResult};

/// The xar magic (`xar!`), big-endian at offset 0.
const XAR_MAGIC: u32 = 0x7861_7221;
/// The xar header size (28 bytes) and version (1).
const XAR_HEADER_SIZE: u16 = 28;
const XAR_VERSION: u16 = 1;
/// The xar checksum-algorithm id for SHA-256 (0 none, 1 SHA-1, 2 MD5,
/// 3 SHA-256, 4 SHA-512).
const XAR_CKSUM_SHA256: u32 = 3;
/// The heap reservation the signature slot carries: the CMS DER rides
/// the front of the space, zero-padded to the fixed size — the TOC XML
/// (which the digest covers) is written once, so no signing pass
/// changes it.
const SIGNATURE_SPACE: usize = 4096;
/// The signature element's style: the dotted OID of
/// `ecdsa-with-SHA256`, mirroring the xar tooling's style-OID
/// convention (the verifier-side metadata; the CMS inside is the
/// contract).
const SIGNATURE_STYLE: &str = "ECDSA-SHA256-1.2.840.10045.4.3.2";
/// The fixed member order the flat pkg writes (the order the
/// `productbuild` tooling lists them).
const MEMBERS: [&str; 3] = ["Distribution", "Payload", "Bom"];

/// The flat package specification: the Distribution XML's bundle
/// identifier, version and title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkgSpec {
    /// The package's bundle identifier (`pkg-ref id`).
    pub identifier: String,
    /// The package version (`pkg-ref version`).
    pub version: String,
    /// The human title (`title` and `choice title`).
    pub title: String,
}

/// The layout the builder wrote: the member names in TOC order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkgLayout {
    /// The xar member names, in the deterministic TOC order.
    pub members: Vec<String>,
}

/// The signing outcome: the CMS length that landed in the heap and the
/// certificate count the TOC carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkgSignature {
    /// The CMS DER length (the signature slot is zero-padded to the
    /// fixed reservation around it).
    pub cms_len: usize,
    /// The number of `x509cert` entries (the chain, leaf first).
    pub cert_count: usize,
}

/// The verification outcome (the facts only — the same shape the
/// `hbr-sign` CMS verification reports, named for the pkg surface).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PkgVerification {
    /// The CMS signature verifies under the leaf certificate's key.
    pub signature_valid: bool,
    /// The signed `messageDigest` covers the compressed-TOC digest.
    pub digest_matched: bool,
    /// The embedded chain resolves and every link verifies.
    pub chain_verified: bool,
}

/// Builds the flat .pkg over `payload_root` and writes it to
/// `pkg_path`: the Distribution XML from `spec`, the gzip cpio payload
/// and the Bom over the tree (sorted, fixed timestamps, fixed
/// ownership), the three members in the deterministic TOC order inside
/// a SHA-256-checksummed xar.
///
/// # Errors
///
/// [`DistError::PkgSourceInvalid`] when the payload tree is unreadable
/// or the target unwritable.
pub fn build_pkg(spec: &PkgSpec, payload_root: &Path, pkg_path: &Path) -> DistResult<PkgLayout> {
    // The payload entries: the `.` root first, then every tree entry
    // (sorted walk, links recorded never followed), `./`-prefixed.
    let tokens =
        hbr_fs::walk_sorted(payload_root).map_err(|error| DistError::PkgSourceInvalid {
            detail: format!(
                "the payload tree {} is unreadable: {error}",
                payload_root.display()
            ),
        })?;
    let mut entries = vec![CpioEntry {
        name: ".".to_owned(),
        mode: 0o40755,
        data: Vec::new(),
    }];
    for token in &tokens {
        let rel = token.as_path().to_string_lossy().replace('\\', "/");
        let from = payload_root.join(token.as_path());
        let metadata =
            std::fs::symlink_metadata(&from).map_err(|error| DistError::PkgSourceInvalid {
                detail: format!(
                    "the payload entry {} is unreadable: {error}",
                    from.display()
                ),
            })?;
        let name = format!("./{rel}");
        if metadata.is_dir() {
            entries.push(CpioEntry {
                name,
                mode: crate::bom::real_mode(&metadata),
                data: Vec::new(),
            });
        } else if metadata.is_symlink() {
            let target =
                std::fs::read_link(&from).map_err(|error| DistError::PkgSourceInvalid {
                    detail: format!("the payload link {} is unreadable: {error}", from.display()),
                })?;
            entries.push(CpioEntry {
                name,
                mode: 0o120_777,
                data: target.to_string_lossy().into_owned().into_bytes(),
            });
        } else {
            let data = std::fs::read(&from).map_err(|error| DistError::PkgSourceInvalid {
                detail: format!("the payload file {} is unreadable: {error}", from.display()),
            })?;
            entries.push(CpioEntry {
                name,
                mode: crate::bom::real_mode(&metadata),
                data,
            });
        }
    }
    let payload = render_cpio_gzip(&entries);
    let bom = build_bom(payload_root)?;
    let distribution = render_distribution_xml(spec);
    let member_blobs: Vec<(&str, Vec<u8>)> = vec![
        ("Distribution", distribution.into_bytes()),
        ("Payload", payload),
        ("Bom", bom),
    ];

    let (toc_xml, heap) = render_xar_unsigned(&member_blobs);
    let bytes = render_xar(&toc_xml, &heap);
    if let Some(parent) = pkg_path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| DistError::PkgSourceInvalid {
            detail: format!("the pkg parent {} is unwritable: {error}", parent.display()),
        })?;
    }
    std::fs::write(pkg_path, &bytes).map_err(|error| DistError::PkgSourceInvalid {
        detail: format!("the pkg {} is unwritable: {error}", pkg_path.display()),
    })?;
    Ok(PkgLayout {
        members: MEMBERS.iter().map(|member| (*member).to_owned()).collect(),
    })
}

/// Renders the Distribution XML for `spec` (the `installer-gui-script`
/// shape the `productbuild` tooling writes: the title, the never-custom
/// options, the outline, the choice and the pkg-ref over the payload).
fn render_distribution_xml(spec: &PkgSpec) -> String {
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<installer-gui-script minSpecVersion="1">
    <title>{title}</title>
    <options customize="never" required="true"/>
    <pkg-ref id="{id}"/>
    <choices-outline>
        <line choice="default"/>
    </choices-outline>
    <choice id="default" title="{title}">
        <pkg-ref id="{id}"/>
    </choice>
    <pkg-ref id="{id}" version="{version}" onConclusion="none">Payload</pkg-ref>
</installer-gui-script>
"#,
        title = spec.title,
        id = spec.identifier,
        version = spec.version,
    )
}

/// Renders the unsigned xar pieces: the TOC XML (the checksum entry,
/// then the members with their heap offsets, sizes and SHA-256
/// checksums) and the heap (the TOC-checksum slot, then the member
/// blobs). The member data rides uncompressed (`application/
/// octet-stream` encoding) — the deterministic fixed-settings choice.
fn render_xar_unsigned(member_blobs: &[(&str, Vec<u8>)]) -> (String, Vec<u8>) {
    // The heap: the 32-byte TOC-checksum slot first, then the members
    // in order.
    let mut heap: Vec<u8> = vec![0u8; 32];
    let mut slots = Vec::new();
    for (name, blob) in member_blobs {
        let offset = heap.len();
        let archived = sha256_hex(blob);
        heap.extend_from_slice(blob);
        slots.push((name.to_owned(), offset, blob.len(), archived));
    }
    let mut toc = String::from("<xar><toc>");
    toc.push_str("<checksum style=\"sha256\"><offset>0</offset><size>32</size></checksum>");
    for (id, (name, offset, length, archived)) in slots.iter().enumerate() {
        let _ = write!(
            toc,
            "<file id=\"{}\"><name>{}</name><type>file</type><data>\
             <length>{}</length><offset>{}</offset><size>{}</size>\
             <encoding style=\"application/octet-stream\"/>\
             <archived-checksum style=\"sha256\">{}</archived-checksum>\
             <extracted-checksum style=\"sha256\">{}</extracted-checksum>\
             </data><mode>0644</mode><uid>0</uid><gid>0</gid></file>",
            id + 1,
            name,
            length,
            offset,
            length,
            archived,
            archived,
        );
    }
    toc.push_str("</toc></xar>");
    (toc, heap)
}

/// Renders the full xar bytes: the 28-byte header, the zlib-wrapped
/// TOC, then the heap (the first 32 bytes becoming the compressed-TOC
/// SHA-256 the checksum slot names).
fn render_xar(toc_xml: &str, heap: &[u8]) -> Vec<u8> {
    let uncompressed = toc_xml.as_bytes();
    let compressed = zlib_stored(uncompressed);
    let digest = Sha256::digest(&compressed);
    let mut heap = heap.to_vec();
    heap[0..32].copy_from_slice(&digest);
    let mut out = Vec::with_capacity(28 + compressed.len() + heap.len());
    out.extend_from_slice(&XAR_MAGIC.to_be_bytes());
    out.extend_from_slice(&XAR_HEADER_SIZE.to_be_bytes());
    out.extend_from_slice(&XAR_VERSION.to_be_bytes());
    out.extend_from_slice(
        &u64::try_from(compressed.len())
            .unwrap_or(u64::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(
        &u64::try_from(uncompressed.len())
            .unwrap_or(u64::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(&XAR_CKSUM_SHA256.to_be_bytes());
    out.extend_from_slice(&compressed);
    out.extend_from_slice(&heap);
    out
}

/// Wraps `bytes` in a zlib container with stored deflate blocks (the
/// xar TOC's compression, fixed-settings): the `0x78 0x01` header (the
/// FCHECK sums to zero), the blocks, the Adler-32.
fn zlib_stored(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let mut chunks = bytes.chunks(65_535).peekable();
    if bytes.is_empty() {
        out.extend_from_slice(&[0x01, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        let len = u16::try_from(chunk.len()).unwrap_or(u16::MAX);
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&adler32(bytes).to_be_bytes());
    out
}

/// The Adler-32 checksum (RFC 1950) of `bytes`.
fn adler32(bytes: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// The SHA-256 hex digest of `bytes` (the lowercase hex the TOC and
/// the heap carry; built through `fmt::Write`, never
/// `format!`-collected).
fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Signs `pkg_path` in place: the identity rides the `hbr-sign` CMS
/// seam (a file-loaded identity — no Keychain), the signed data is the
/// SHA-256 of the compressed TOC (the xar tooling's data-to-sign
/// contract), the CMS lands in the fixed heap reservation the
/// `<signature>` element names and the chain rides the `<x509cert>`
/// entries. The TOC XML is written once, so the bytes are
/// deterministic for a fixed identity and clock.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg does not parse,
/// [`DistError::PkgSignatureFailed`] when the CMS emission fails or the
/// signature exceeds the reservation.
pub fn sign_pkg(
    pkg_path: &Path,
    identity: &CodeSignIdentity,
    signing_time_unix: u64,
) -> DistResult<PkgSignature> {
    let bad_container = |detail: String| DistError::PkgContainerUnreadable { detail };
    let sign_failed = |detail: String| DistError::PkgSignatureFailed { detail };
    let bytes = std::fs::read(pkg_path).map_err(|error| {
        bad_container(format!(
            "the pkg {} is unreadable: {error}",
            pkg_path.display()
        ))
    })?;
    let parsed = parse_xar(&bytes)?;
    // The certs: the chain, leaf first, DER-encoded.
    let mut certs: Vec<Vec<u8>> = Vec::new();
    for certificate in &identity.chain {
        let der = certificate
            .to_der()
            .map_err(|error| sign_failed(format!("the certificate does not encode: {error}")))?;
        certs.push(der);
    }
    // The heap after signing: [0..32] digest slot, [32..32+SPACE) the
    // signature, then the certs — every offset known before the TOC is
    // written, so the TOC (and the digest it covers) never moves.
    let cert_slots: Vec<(usize, usize)> = {
        let mut at = 32 + SIGNATURE_SPACE;
        certs
            .iter()
            .map(|der| {
                let slot = (at, der.len());
                at += der.len();
                slot
            })
            .collect()
    };
    // The signed TOC: the unsigned members, then the signature and
    // cert entries.
    let mut toc = String::from("<xar><toc>");
    toc.push_str("<checksum style=\"sha256\"><offset>0</offset><size>32</size></checksum>");
    for (at, member) in parsed.members.iter().enumerate() {
        let _ = write!(
            toc,
            "<file id=\"{}\"><name>{}</name><type>file</type><data>\
             <length>{}</length><offset>{}</offset><size>{}</size>\
             <encoding style=\"application/octet-stream\"/>\
             <archived-checksum style=\"sha256\">{}</archived-checksum>\
             <extracted-checksum style=\"sha256\">{}</extracted-checksum>\
             </data><mode>0644</mode><uid>0</uid><gid>0</gid></file>",
            at + 1,
            member.name,
            member.length,
            member.offset,
            member.length,
            member.archived_checksum,
            member.extracted_checksum,
        );
    }
    let _ = write!(
        toc,
        "<signature style=\"{SIGNATURE_STYLE}\"><offset>32</offset>\
         <size>{SIGNATURE_SPACE}</size></signature>"
    );
    for (offset, length) in &cert_slots {
        let _ = write!(
            toc,
            "<x509cert><offset>{offset}</offset><size>{length}</size></x509cert>"
        );
    }
    toc.push_str("</toc></xar>");
    let uncompressed = toc.as_bytes();
    let compressed = zlib_stored(uncompressed);
    let digest: [u8; 32] = Sha256::digest(&compressed).into();
    // The CMS over the compressed-TOC digest — the signer abstraction
    // (`hbr_sign`'s CMS emission), the file identity's key, no
    // Keychain.
    let cms = emit_cms(identity, &digest, signing_time_unix)
        .map_err(|error| sign_failed(format!("the CMS emission failed: {error}")))?;
    if cms.len() > SIGNATURE_SPACE {
        return Err(sign_failed(format!(
            "the CMS DER is {} bytes, past the {SIGNATURE_SPACE}-byte signature slot",
            cms.len()
        )));
    }
    let certs_len: usize = certs.iter().map(Vec::len).sum();
    let mut heap = vec![0u8; 32 + SIGNATURE_SPACE + certs_len];
    heap[0..32].copy_from_slice(&digest);
    heap[32..32 + cms.len()].copy_from_slice(&cms);
    for (der, slot) in certs.iter().zip(&cert_slots) {
        let (offset, _) = *slot;
        let end = offset + der.len();
        heap[offset..end].copy_from_slice(der);
    }
    let mut out = Vec::with_capacity(28 + compressed.len() + heap.len());
    out.extend_from_slice(&XAR_MAGIC.to_be_bytes());
    out.extend_from_slice(&XAR_HEADER_SIZE.to_be_bytes());
    out.extend_from_slice(&XAR_VERSION.to_be_bytes());
    out.extend_from_slice(
        &u64::try_from(compressed.len())
            .unwrap_or(u64::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(
        &u64::try_from(uncompressed.len())
            .unwrap_or(u64::MAX)
            .to_be_bytes(),
    );
    out.extend_from_slice(&XAR_CKSUM_SHA256.to_be_bytes());
    out.extend_from_slice(&compressed);
    out.extend_from_slice(&heap);
    std::fs::write(pkg_path, &out).map_err(|error| {
        bad_container(format!(
            "the pkg {} is unwritable: {error}",
            pkg_path.display()
        ))
    })?;
    Ok(PkgSignature {
        cms_len: cms.len(),
        cert_count: certs.len(),
    })
}

/// Verifies the signature of `pkg_path`: the compressed-TOC digest is
/// recomputed, the CMS parsed out of the signature slot (the DER's own
/// length inside the fixed reservation) and the whole verification —
/// signature, digest match, chain walk — rides `hbr_sign`'s CMS
/// verifier.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg or its signature
/// slot does not parse.
pub fn verify_pkg_signature(pkg_path: &Path) -> DistResult<PkgVerification> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let bytes = std::fs::read(pkg_path).map_err(|error| {
        bad(format!(
            "the pkg {} is unreadable: {error}",
            pkg_path.display()
        ))
    })?;
    let parsed = parse_xar(&bytes)?;
    if !parsed.signed {
        return Err(bad("the pkg TOC carries no signature element".to_owned()));
    }
    let (sig_offset, sig_size) = parsed
        .signature
        .ok_or_else(|| bad("the pkg TOC carries no signature element".to_owned()))?;
    let start = 28 + parsed.toc_compressed_len + sig_offset;
    let Some(space) = bytes.get(start..start + sig_size) else {
        return Err(bad("the signature slot ends early".to_owned()));
    };
    // The CMS DER's true length inside the zero-padded reservation:
    // the leading SEQUENCE's own TLV length.
    let cms_len = der_sequence_len(space)
        .ok_or_else(|| bad("the signature slot holds no CMS DER".to_owned()))?;
    let cms = space
        .get(..cms_len)
        .ok_or_else(|| bad("the signature slot ends early".to_owned()))?;
    let digest: [u8; 32] = Sha256::digest(&bytes[28..28 + parsed.toc_compressed_len]).into();
    let verification = verify_cms(cms, &digest)
        .map_err(|error| bad(format!("the CMS does not verify: {error}")))?;
    Ok(PkgVerification {
        signature_valid: verification.signature_valid,
        digest_matched: verification.directory_hash_matched,
        chain_verified: verification.chain_verified,
    })
}

/// The true DER length of the leading SEQUENCE in `bytes` (the TLV
/// header's own length arithmetic; `None` when the bytes do not start
/// with a SEQUENCE or the length overruns).
fn der_sequence_len(bytes: &[u8]) -> Option<usize> {
    if bytes.first() != Some(&0x30) {
        return None;
    }
    let (len, header) = match bytes.get(1)? {
        // Short form: the length byte is the length.
        first if first & 0x80 == 0 => (u64::from(*first), 2usize),
        // Long form: the low bits name the length-of-length.
        first => {
            let count = usize::from(first & 0x7f);
            if count == 0 || count > 4 {
                return None;
            }
            let raw = bytes.get(2..2 + count)?;
            let mut value = 0u64;
            for byte in raw {
                value = (value << 8) | u64::from(*byte);
            }
            (value, 2 + count)
        }
    };
    let len = usize::try_from(len).ok()?;
    let total = len.checked_add(header)?;
    (total <= bytes.len()).then_some(total)
}

/// One member the TOC lists: its name, heap offset, length and the two
/// SHA-256 checksums (the same bytes for the stored encoding).
struct TocMember {
    name: String,
    offset: usize,
    length: usize,
    archived_checksum: String,
    extracted_checksum: String,
}

/// The parsed xar: the header fields, the TOC members, the signature
/// slot when present.
struct ParsedXar {
    toc_compressed_len: usize,
    members: Vec<TocMember>,
    signature: Option<(usize, usize)>,
    signed: bool,
}

/// Parses the xar container hobereau writes (the header, the TOC XML's
/// member and signature elements). The reader is the parse-back the
/// T2 pins ride — it reads this crate's own containers, the same
/// contract `read_ipa` has.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the container does not
/// parse.
fn parse_xar(bytes: &[u8]) -> DistResult<ParsedXar> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    if bytes.len() < 28 {
        return Err(bad("the pkg is too short for a xar header".to_owned()));
    }
    if u32::from_be_bytes(bytes[0..4].try_into().expect("magic")) != XAR_MAGIC {
        return Err(bad("the pkg magic does not match".to_owned()));
    }
    if u16::from_be_bytes(bytes[4..6].try_into().expect("size")) != XAR_HEADER_SIZE {
        return Err(bad("the pkg header size is not 28".to_owned()));
    }
    if u16::from_be_bytes(bytes[6..8].try_into().expect("version")) != XAR_VERSION {
        return Err(bad("the pkg header version is not 1".to_owned()));
    }
    let compressed = u64::from_be_bytes(bytes[8..16].try_into().expect("toc compressed"));
    let uncompressed = u64::from_be_bytes(bytes[16..24].try_into().expect("toc uncompressed"));
    let alg = u32::from_be_bytes(bytes[24..28].try_into().expect("alg"));
    if alg != XAR_CKSUM_SHA256 {
        return Err(bad("the pkg TOC checksum is not SHA-256".to_owned()));
    }
    let compressed =
        usize::try_from(compressed).map_err(|_| bad("the TOC length overflows".to_owned()))?;
    let uncompressed =
        usize::try_from(uncompressed).map_err(|_| bad("the TOC length overflows".to_owned()))?;
    let Some(compressed_toc) = bytes.get(28..28 + compressed) else {
        return Err(bad("the compressed TOC ends early".to_owned()));
    };
    // The TOC XML: the stored zlib wrapper inflates to the uncompressed
    // length the header names.
    let toc_xml = zlib_stored_inflate(compressed_toc, uncompressed)?;
    let toc = std::str::from_utf8(&toc_xml)
        .map_err(|_| bad("the TOC XML is not UTF-8".to_owned()))?
        .to_owned();
    // The members: every `<file id="…">` element's name and data slot.
    let mut members = Vec::new();
    let mut cursor = 0usize;
    while let Some(at) = toc[cursor..].find("<file id=") {
        let start = cursor + at;
        let Some(end) = toc[start..].find("</file>") else {
            return Err(bad("the TOC file element ends early".to_owned()));
        };
        let element = &toc[start..start + end];
        let name = xml_element(element, "name")
            .ok_or_else(|| bad("the TOC file element carries no name".to_owned()))?;
        let offset = xml_element(element, "offset")
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| bad("the TOC file element carries no offset".to_owned()))?;
        let length = xml_element(element, "length")
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| bad("the TOC file element carries no length".to_owned()))?;
        let archived_checksum = xml_element(element, "archived-checksum").unwrap_or_default();
        let extracted_checksum = xml_element(element, "extracted-checksum").unwrap_or_default();
        members.push(TocMember {
            name,
            offset,
            length,
            archived_checksum,
            extracted_checksum,
        });
        cursor = start + end;
    }
    if members.is_empty() {
        return Err(bad("the TOC lists no members".to_owned()));
    }
    // The signature element, when present.
    let signature = toc.find("<signature").map(|at| {
        let Some(end) = toc[at..].find("</signature>") else {
            return Err(bad("the signature element ends early".to_owned()));
        };
        let element = &toc[at..at + end];
        let offset: usize = xml_element(element, "offset")
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| bad("the signature element carries no offset".to_owned()))?;
        let size: usize = xml_element(element, "size")
            .and_then(|text| text.parse().ok())
            .ok_or_else(|| bad("the signature element carries no size".to_owned()))?;
        Ok((offset, size))
    });
    let signature = match signature {
        Some(Ok(slot)) => Some(slot),
        Some(Err(error)) => return Err(error),
        None => None,
    };
    Ok(ParsedXar {
        toc_compressed_len: compressed,
        members,
        signature,
        signed: signature.is_some(),
    })
}

/// The text of `<tag>…</tag>` inside `element` (first occurrence).
fn xml_element(element: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let at = element.find(&open)?;
    let rest = &element[at + open.len()..];
    let end = rest.find(&close)?;
    Some(rest[..end].to_owned())
}

/// Inflates a zlib stored-block container the writer produces (the
/// mirror of [`zlib_stored`]): the header checked, the blocks walked,
/// the Adler-32 verified.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the container does not
/// parse or fails its checksums.
fn zlib_stored_inflate(bytes: &[u8], expected_len: usize) -> DistResult<Vec<u8>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    if bytes.len() < 6 {
        return Err(bad("the zlib container is too short".to_owned()));
    }
    if bytes[0] != 0x78 || bytes[1] != 0x01 {
        return Err(bad("the zlib header does not match".to_owned()));
    }
    let mut out = Vec::with_capacity(expected_len);
    let mut at = 2usize;
    loop {
        let Some(header) = bytes.get(at..at + 5) else {
            return Err(bad("the deflate stream ends mid-block".to_owned()));
        };
        let bfinal = header[0] & 0x01 != 0;
        if header[0] & 0x06 != 0 {
            return Err(bad("the deflate block is not stored".to_owned()));
        }
        let len = u16::from_le_bytes([header[1], header[2]]) as usize;
        let nlen = u16::from_le_bytes([header[3], header[4]]);
        if u16::from_le_bytes([header[1], header[2]]) != !nlen {
            return Err(bad(
                "the stored block length disagrees with its complement".to_owned()
            ));
        }
        let Some(chunk) = bytes.get(at + 5..at + 5 + len) else {
            return Err(bad("the stored block payload ends early".to_owned()));
        };
        out.extend_from_slice(chunk);
        at += 5 + len;
        if bfinal {
            break;
        }
    }
    let Some(trailer) = bytes.get(at..at + 4) else {
        return Err(bad("the zlib trailer is missing".to_owned()));
    };
    let adler = u32::from_be_bytes(trailer.try_into().expect("adler slice"));
    if adler32(&out) != adler {
        return Err(bad("the zlib payload fails its Adler-32".to_owned()));
    }
    if out.len() != expected_len {
        return Err(bad("the TOC length disagrees with the header".to_owned()));
    }
    Ok(out)
}

/// The pkg's member names, in TOC order (the parse-back the T2 pins
/// ride).
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg does not parse.
pub fn read_pkg_members(pkg_path: &Path) -> DistResult<Vec<String>> {
    let bytes = std::fs::read(pkg_path).map_err(|error| DistError::PkgContainerUnreadable {
        detail: format!("the pkg {} is unreadable: {error}", pkg_path.display()),
    })?;
    Ok(parse_xar(&bytes)?
        .members
        .into_iter()
        .map(|member| member.name)
        .collect())
}

/// The pkg's payload parse-back: every cpio entry's name and bytes
/// (the gzip and cpio layers verified on the way). Reads the
/// containers [`build_pkg`] produces.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg, its zlib/gzip
/// wrappers or its cpio stream do not parse.
pub fn read_pkg_payload(pkg_path: &Path) -> DistResult<Vec<(String, Vec<u8>)>> {
    let blob = pkg_member(pkg_path, "Payload")?;
    let cpio = gzip_stored_inflate(&blob)?;
    Ok(parse_cpio(&cpio)?
        .into_iter()
        .map(|(name, _mode, data)| (name, data))
        .collect())
}

/// The pkg's Bom parse-back: every path record (path, mode, kind, size,
/// link target). Reads the containers [`build_pkg`] produces.
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg or its Bom does
/// not parse.
pub fn read_pkg_bom(pkg_path: &Path) -> DistResult<Vec<BomRecord>> {
    let blob = pkg_member(pkg_path, "Bom")?;
    parse_bom(&blob)
}

/// The member blob at `name` (the heap slice the TOC names).
///
/// # Errors
///
/// [`DistError::PkgContainerUnreadable`] when the pkg or the member
/// does not parse.
fn pkg_member(pkg_path: &Path, name: &str) -> DistResult<Vec<u8>> {
    let bad = |detail: String| DistError::PkgContainerUnreadable { detail };
    let bytes = std::fs::read(pkg_path).map_err(|error| {
        bad(format!(
            "the pkg {} is unreadable: {error}",
            pkg_path.display()
        ))
    })?;
    let parsed = parse_xar(&bytes)?;
    let member = parsed
        .members
        .iter()
        .find(|member| member.name == name)
        .ok_or_else(|| bad(format!("the pkg carries no {name} member")))?;
    let start = 28 + parsed.toc_compressed_len + member.offset;
    bytes
        .get(start..start + member.length)
        .map(Vec::from)
        .ok_or_else(|| bad(format!("the {name} member ends early")))
}
