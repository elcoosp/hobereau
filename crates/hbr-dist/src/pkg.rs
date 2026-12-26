//! The flat .pkg builder (HM-86 slice b): the xar container, the
//! `PackageInfo` XML, the cpio payload and the Bom assembled in Rust so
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
//! signing closed loop (CMS emission over the TOC checksum, verification
//! through `hbr_sign::verify_cms`) runs everywhere. The xar header (28
//! bytes, big-endian: magic, size, version, compressed and uncompressed
//! TOC lengths, checksum-algorithm id — `3` names SHA-256), the
//! `<x-signature style="CMS">` element with the inline `<KeyInfo>`
//! certificates and the "the signature covers the TOC checksum of the
//! compressed TOC" contract follow the format `pkgutil
//! --check-signature` reads.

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
/// The signature element's style: the CMS `SignedData` the modern xar
/// tooling writes in the `<x-signature>` element. `pkgutil
/// --check-signature` reads this element (and ignores the legacy raw
/// `<signature>` shape for a CMS blob).
const SIGNATURE_STYLE: &str = "CMS";
/// The XML Signature namespace the `<KeyInfo>` certificate carrier uses
/// (the shape the xar tooling writes for the signer's chain).
const XSLT_KEYINFO_NS: &str = "http://www.w3.org/2000/09/xmldsig#";
/// The fixed member order the flat pkg writes (the order the
/// `pkgbuild` component package lists them).
const MEMBERS: [&str; 3] = ["PackageInfo", "Payload", "Bom"];

/// The flat package specification: the bundle identifier and version
/// (`PackageInfo`'s `identifier` and `version`) plus the human title.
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
    /// The number of `<X509Certificate>` entries the inline `<KeyInfo>`
    /// carries (the chain, leaf first).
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
/// `pkg_path`: the `PackageInfo` XML from `spec`, the gzip cpio payload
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
    let payload_bytes: usize = entries.iter().map(|entry| entry.data.len()).sum();
    let package_info = render_package_info(spec, entries.len(), payload_bytes);
    let member_blobs: Vec<(&str, Vec<u8>)> = vec![
        ("PackageInfo", package_info.into_bytes()),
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

/// Renders the `PackageInfo` XML for `spec` (the `pkgbuild` component
/// package shape `installer` reads: the bundle identifier, version, the
/// `format-version="2"` marker and the payload file/byte counts). A
/// top-level `Distribution` would make the archive a product archive
/// whose `pkg-ref` must address an embedded component package; a
/// component flat package carries `PackageInfo` directly and installs
/// on its own.
fn render_package_info(spec: &PkgSpec, file_count: usize, payload_bytes: usize) -> String {
    let install_kbytes = payload_bytes.div_ceil(1024);
    format!(
        r#"<?xml version="1.0" encoding="utf-8"?>
<pkg-info overwrite-permissions="true" relocatable="false" identifier="{id}" postinstall-action="none" version="{version}" format-version="2" install-location="/" auth="root">
    <payload numberOfFiles="{file_count}" installKBytes="{install_kbytes}"/>
    <bundle-version/>
    <upgrade-bundle/>
    <update-bundle/>
    <atomic-update-bundle/>
    <strict-identifier/>
    <relocate/>
</pkg-info>
"#,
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
        toc.push_str(&render_member_xml(
            id + 1,
            name,
            *offset,
            *length,
            archived,
            archived,
        ));
    }
    toc.push_str("</toc></xar>");
    (toc, heap)
}

/// Renders one `<file>` member element: the data slot (offset, size, the
/// stored-encoding checksum pair) plus the metadata `installer`'s xar
/// reader expects (`ctime`/`mtime`/`atime`, `user`/`group`, the numeric
/// ownership, mode, device and inode). The timestamps and ownership are
/// fixed so the container stays deterministic across hosts and roots.
fn render_member_xml(
    id: usize,
    name: &str,
    offset: usize,
    length: usize,
    archived: &str,
    extracted: &str,
) -> String {
    format!(
        "<file id=\"{id}\"><name>{name}</name><type>file</type><data>\
         <length>{length}</length><offset>{offset}</offset><size>{length}</size>\
         <encoding style=\"application/octet-stream\"/>\
         <archived-checksum style=\"sha256\">{archived}</archived-checksum>\
         <extracted-checksum style=\"sha256\">{extracted}</extracted-checksum>\
         </data><ctime>1970-01-01T00:00:00Z</ctime>\
         <mtime>1970-01-01T00:00:00Z</mtime><atime>1970-01-01T00:00:00Z</atime>\
         <group>wheel</group><gid>0</gid><user>root</user><uid>0</uid>\
         <mode>0644</mode><deviceno>0</deviceno><inode>{id}</inode></file>"
    )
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
/// seam (a file-loaded identity — no Keychain), the CMS is a detached
/// `SignedData` over the TOC checksum (the SHA-256 of the compressed
/// TOC, the xar tooling's data-to-sign contract), it lands in the fixed
/// heap reservation the `<x-signature style="CMS">` element names and
/// the chain rides the inline `<KeyInfo>` base64 certificate entries.
/// The member blobs are copied through unchanged at their new offsets.
/// The TOC XML is written once, so the bytes are deterministic for a
/// fixed identity and clock.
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
    let heap_start = 28 + parsed.toc_compressed_len;
    // The member blobs as they stand in the heap — the signer copies them
    // through unchanged, so the signed pkg keeps its payload.
    let mut member_blobs: Vec<Vec<u8>> = Vec::with_capacity(parsed.members.len());
    for member in &parsed.members {
        let start = heap_start + member.offset;
        let blob = bytes
            .get(start..start + member.length)
            .ok_or_else(|| bad_container(format!("the {} member ends early", member.name)))?;
        member_blobs.push(blob.to_vec());
    }
    // The certificate chain: DER, leaf first, in the inline base64
    // `<KeyInfo>` the x-signature element carries.
    let mut certs_der: Vec<Vec<u8>> = Vec::with_capacity(identity.chain.len());
    for certificate in &identity.chain {
        let der = certificate
            .to_der()
            .map_err(|error| sign_failed(format!("the certificate does not encode: {error}")))?;
        certs_der.push(der);
    }
    let key_info = render_key_info(&certs_der);
    // The signed heap layout: the 32-byte TOC-checksum slot, the fixed
    // CMS reservation, then the member blobs at their new offsets.
    let mut toc = String::from("<xar><toc>");
    toc.push_str("<checksum style=\"sha256\"><offset>0</offset><size>32</size></checksum>");
    let _ = write!(
        toc,
        "<x-signature style=\"{SIGNATURE_STYLE}\"><offset>32</offset>\
         <size>{SIGNATURE_SPACE}</size>{key_info}</x-signature>"
    );
    let mut member_offset = 32 + SIGNATURE_SPACE;
    for (at, (member, blob)) in parsed.members.iter().zip(&member_blobs).enumerate() {
        let checksum = sha256_hex(blob);
        toc.push_str(&render_member_xml(
            at + 1,
            &member.name,
            member_offset,
            blob.len(),
            &checksum,
            &checksum,
        ));
        member_offset += blob.len();
    }
    toc.push_str("</toc></xar>");
    let uncompressed = toc.as_bytes();
    let compressed = zlib_stored(uncompressed);
    // The xar contract: the checksum is the SHA-256 of the *compressed*
    // TOC; the detached CMS content is that checksum, so the signed
    // `messageDigest` attribute is its SHA-256.
    let toc_digest: [u8; 32] = Sha256::digest(&compressed).into();
    let cms_digest: [u8; 32] = Sha256::digest(toc_digest).into();
    // The CMS over the detached TOC checksum — the signer abstraction
    // (`hbr_sign`'s CMS emission), the file identity's key, no
    // Keychain.
    let cms = emit_cms(identity, &cms_digest, signing_time_unix)
        .map_err(|error| sign_failed(format!("the CMS emission failed: {error}")))?;
    if cms.len() > SIGNATURE_SPACE {
        return Err(sign_failed(format!(
            "the CMS DER is {} bytes, past the {SIGNATURE_SPACE}-byte signature slot",
            cms.len()
        )));
    }
    let member_bytes: usize = member_blobs.iter().map(Vec::len).sum();
    let mut heap = Vec::with_capacity(32 + SIGNATURE_SPACE + member_bytes);
    heap.resize(32 + SIGNATURE_SPACE, 0);
    heap[0..32].copy_from_slice(&toc_digest);
    heap[32..32 + cms.len()].copy_from_slice(&cms);
    for blob in &member_blobs {
        heap.extend_from_slice(blob);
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
        cert_count: certs_der.len(),
    })
}

/// Renders the inline `<KeyInfo>` XML Signature carrier for the xar
/// `<x-signature>` element: the DER certificates base64-encoded, 64
/// columns to the line, leaf first — the shape `pkgutil` reads.
fn render_key_info(certs_der: &[Vec<u8>]) -> String {
    let mut xml = format!("<KeyInfo xmlns=\"{XSLT_KEYINFO_NS}\"><X509Data>");
    for der in certs_der {
        let encoded = base64_standard(der);
        xml.push_str("<X509Certificate>");
        for (line, chunk) in encoded.as_bytes().chunks(64).enumerate() {
            if line > 0 {
                xml.push('\n');
            }
            xml.push_str(std::str::from_utf8(chunk).expect("base64 is ASCII"));
        }
        xml.push_str("</X509Certificate>");
    }
    xml.push_str("</X509Data></KeyInfo>");
    xml
}

/// The standard base64 alphabet (RFC 4648 §4, padded) — the XML
/// Signature certificate carrier uses it, unlike the unpadded
/// base64url the JWS token path rides.
fn base64_standard(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let b2 = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[triple as usize & 0x3f] as char);
        } else {
            out.push('=');
        }
    }
    out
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
    // The TOC checksum is the SHA-256 of the compressed TOC; the CMS
    // signs that checksum as its detached content, so its signed
    // `messageDigest` attribute is the checksum's own SHA-256.
    let toc_digest: [u8; 32] = Sha256::digest(&bytes[28..28 + parsed.toc_compressed_len]).into();
    let heap_start = 28 + parsed.toc_compressed_len;
    let stored_checksum = bytes
        .get(heap_start..heap_start + 32)
        .ok_or_else(|| bad("the TOC checksum slot ends early".to_owned()))?;
    if stored_checksum != toc_digest.as_slice() {
        return Err(bad(
            "the TOC checksum slot disagrees with the compressed TOC".to_owned(),
        ));
    }
    let cms_digest: [u8; 32] = Sha256::digest(toc_digest).into();
    let verification = verify_cms(cms, &cms_digest)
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

/// One member the TOC lists: its name, heap offset and length.
struct TocMember {
    name: String,
    offset: usize,
    length: usize,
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
        members.push(TocMember {
            name,
            offset,
            length,
        });
        cursor = start + end;
    }
    if members.is_empty() {
        return Err(bad("the TOC lists no members".to_owned()));
    }
    // The signature element, when present: the modern `<x-signature>`
    // carries the CMS, the legacy `<signature>` the raw shape.
    let signature = parse_signature_slot(&toc, &bad)?;
    Ok(ParsedXar {
        toc_compressed_len: compressed,
        members,
        signature,
        signed: signature.is_some(),
    })
}

/// Parses the `<x-signature>` (preferred, the CMS carrier the writer
/// emits) or the legacy `<signature>` element's `(offset, size)` heap
/// slot.
fn parse_signature_slot(
    toc: &str,
    bad: &dyn Fn(String) -> DistError,
) -> DistResult<Option<(usize, usize)>> {
    let (at, close) = if let Some(at) = toc.find("<x-signature") {
        (at, "</x-signature>")
    } else if let Some(at) = toc.find("<signature") {
        (at, "</signature>")
    } else {
        return Ok(None);
    };
    let Some(end) = toc[at..].find(close) else {
        return Err(bad("the signature element ends early".to_owned()));
    };
    let element = &toc[at..at + end];
    let offset: usize = xml_element(element, "offset")
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| bad("the signature element carries no offset".to_owned()))?;
    let size: usize = xml_element(element, "size")
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| bad("the signature element carries no size".to_owned()))?;
    Ok(Some((offset, size)))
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

#[cfg(test)]
mod tests {
    use super::{base64_standard, render_key_info};

    #[test]
    fn base64_standard_matches_rfc4648_vectors() {
        let vectors: [(&[u8], &str); 7] = [
            (b"", ""),
            (b"f", "Zg=="),
            (b"fo", "Zm8="),
            (b"foo", "Zm9v"),
            (b"foob", "Zm9vYg=="),
            (b"fooba", "Zm9vYmE="),
            (b"foobar", "Zm9vYmFy"),
        ];
        for (bytes, expected) in vectors {
            assert_eq!(
                base64_standard(bytes),
                expected,
                "RFC 4648 vector {bytes:?}"
            );
        }
    }

    #[test]
    fn render_key_info_wraps_certificates_at_64_columns_leaf_first() {
        let certs = vec![vec![0xabu8; 100], vec![0xcd_u8; 3]];
        let xml = render_key_info(&certs);
        assert!(xml.starts_with(
            "<KeyInfo xmlns=\"http://www.w3.org/2000/09/xmldsig#\"><X509Data>\
             <X509Certificate>"
        ));
        assert!(xml.contains("</X509Certificate><X509Certificate>"));
        assert!(xml.ends_with("</X509Certificate></X509Data></KeyInfo>"));
        for certificate in xml.split("<X509Certificate>").skip(1) {
            let body = certificate
                .split("</X509Certificate>")
                .next()
                .expect("the certificate body closes");
            assert!(
                body.lines().all(|line| line.len() <= 64),
                "a base64 line exceeds 64 columns: {body}"
            );
        }
    }
}
