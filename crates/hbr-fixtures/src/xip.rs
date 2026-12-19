//! The xip fixture builders (HM-101): synthetic Apple XIP archives whose
//! two runs are byte-identical — a newc cpio encoder, the pbzx chunk
//! wrapper (xz chunks through the same library the importer decodes with,
//! so the round trip exercises the real decoder), and the xar container
//! builder (zlib TOC, sha1/sha256 checksum styles). The sdk-import tests
//! (hbr-sdk) and the CLI verb tests (hbr-cli) share them; a real
//! multi-gigabyte `Xcode.xip` is never committed (the FENCE line and
//! ADR-0031: no SDK content ships in the repository).

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

/// Lowercases one digest byte as two hex characters.
fn byte_hex(byte: u8) -> String {
    let mut out = String::with_capacity(2);
    let _ = write!(out, "{byte:02x}");
    out
}

/// The mode words the fixture trees carry.
pub const MODE_DIR: u32 = 0o040_755;
/// The mode word for a regular fixture file.
pub const MODE_FILE: u32 = 0o100_644;
/// The mode word for a fixture symlink.
pub const MODE_SYMLINK: u32 = 0o120_777;

/// One entry of a fixture cpio tree: archive-relative path, mode word,
/// body bytes (file bytes, symlink target, or empty for directories).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XipEntry {
    /// The archive-relative path (`./`-prefixed like Apple's packager).
    pub path: String,
    /// The full mode word.
    pub mode: u32,
    /// The body bytes.
    pub data: Vec<u8>,
}

impl XipEntry {
    /// A directory entry.
    #[must_use]
    pub fn dir(path: &str) -> Self {
        Self {
            path: path.to_owned(),
            mode: MODE_DIR,
            data: Vec::new(),
        }
    }

    /// A regular-file entry.
    #[must_use]
    pub fn file(path: &str, data: &[u8]) -> Self {
        Self {
            path: path.to_owned(),
            mode: MODE_FILE,
            data: data.to_vec(),
        }
    }

    /// A symlink entry whose body is the target path.
    #[must_use]
    pub fn symlink(path: &str, target: &str) -> Self {
        Self {
            path: path.to_owned(),
            mode: MODE_SYMLINK,
            data: target.as_bytes().to_vec(),
        }
    }
}

/// A tiny iPhoneOS.sdk stand-in: a directory, a plist, a text-based stub
/// and a symlink — the shape real SDK trees carry, at fixture scale.
#[must_use]
pub fn iphoneos_sdk_tree() -> Vec<XipEntry> {
    vec![
        XipEntry::dir("./iPhoneOS.sdk"),
        XipEntry::file(
            "./iPhoneOS.sdk/SDKSettings.plist",
            b"<?xml version=\"1.0\"?><plist><dict>\
              <key>Version</key><string>26.4</string>\
              </dict></plist>",
        ),
        XipEntry::file(
            "./iPhoneOS.sdk/usr/lib/libSystem.tbd",
            b"--- !tapi-tbd\narchs: [arm64]\n",
        ),
        XipEntry::symlink("./iPhoneOS.sdk/usr/lib/libinternal.dylib", "libSystem.tbd"),
    ]
}

/// Encodes entries as a newc-format cpio archive: the `070701` magic,
/// 110-byte ASCII-hex headers, NUL-terminated names, byte bodies,
/// 4-byte alignment from the archive start, and the `TRAILER!!!` entry
/// that ends every well-formed stream.
///
/// # Panics
///
/// When an entry name or body exceeds `u32` capacity: fixture trees are
/// small static shapes, an oversized entry is a builder bug.
#[must_use]
pub fn cpio(entries: &[XipEntry]) -> Vec<u8> {
    fn hex8(value: u32) -> String {
        format!("{value:08x}")
    }
    let mut out = Vec::new();
    for entry in entries {
        let name = format!("{}\0", entry.path);
        let start = out.len() as u64;
        out.extend_from_slice(b"070701");
        for value in [
            0u32,                                                              // ino
            entry.mode,                                                        // mode
            0,                                                                 // uid
            0,                                                                 // gid
            1,                                                                 // nlink
            0,                                                                 // mtime
            u32::try_from(entry.data.len()).expect("fixture entries fit u32"), // filesize
            0,                                                                 // devmajor
            0,                                                                 // devminor
            0,                                                                 // rdevmajor
            0,                                                                 // devminor
            u32::try_from(name.len()).expect("fixture names fit u32"),         // namesize
            0,                                                                 // check
        ] {
            out.extend_from_slice(hex8(value).as_bytes());
        }
        out.extend_from_slice(name.as_bytes());
        while !(out.len() as u64 - start).is_multiple_of(4) {
            out.push(0);
        }
        out.extend_from_slice(&entry.data);
        while !(out.len() as u64 - start).is_multiple_of(4) {
            out.push(0);
        }
    }
    let trailer: &[u8] = b"TRAILER!!!\0";
    let start = out.len() as u64;
    out.extend_from_slice(b"070701");
    for value in [
        0u32,
        0,
        0,
        0,
        1,
        0,
        0,
        0,
        0,
        0,
        0,
        u32::try_from(trailer.len()).expect("the trailer name fits u32"),
        0,
    ] {
        out.extend_from_slice(hex8(value).as_bytes());
    }
    out.extend_from_slice(trailer);
    while !(out.len() as u64 - start).is_multiple_of(4) {
        out.push(0);
    }
    out
}

/// Wraps payloads as a pbzx stream: the `pbzx` magic, a zero version
/// word, then one chunk per payload — each a big-endian compressed
/// length, an uncompressed length, and an independently xz-compressed
/// stream. An empty payload encodes a legal empty chunk (it inflates to
/// zero bytes and adds nothing to the tree).
///
/// # Panics
///
/// When the xz encoder fails: the fixture payloads are small static
/// trees, a compression failure is a broken environment.
#[must_use]
pub fn pbzx(payloads: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(b"pbzx");
    out.extend_from_slice(&[0, 0, 0, 0]);
    for payload in payloads {
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(payload), &mut compressed)
            .expect("the fixture payload compresses");
        out.extend_from_slice(&(compressed.len() as u64).to_be_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        out.extend_from_slice(&compressed);
    }
    out
}

/// Builds a minimal xar container: the 28-byte header, a zlib-compressed
/// XML TOC naming one `payload` file entry, then the heap holding the
/// payload bytes. `checksum_style` selects the archived-checksum style
/// the TOC stamps: `sha1` (Apple's own XIP style), `sha256`, or any other
/// string — recorded but not recomputable by the importer, which lets the
/// corruption tests reach the decoders past the checksum gate.
///
/// # Panics
///
/// When the TOC zlib encoder fails: the TOC is a small static document.
#[must_use]
pub fn xip(payload: &[u8], checksum_style: &str) -> Vec<u8> {
    let checksum_value = match checksum_style {
        "sha1" => {
            use sha1::Digest as _;
            let mut hasher = sha1::Sha1::new();
            hasher.update(payload);
            hasher
                .finalize()
                .iter()
                .map(|byte| byte_hex(*byte))
                .collect::<String>()
        }
        "sha256" => {
            use sha2::Digest as _;
            let mut hasher = sha2::Sha256::new();
            hasher.update(payload);
            hasher
                .finalize()
                .iter()
                .map(|byte| byte_hex(*byte))
                .collect::<String>()
        }
        _ => String::new(),
    };
    let (extracted_style, extracted_value) =
        if checksum_style == "sha1" || checksum_style == "sha256" {
            let value = {
                use sha2::Digest as _;
                let mut hasher = sha2::Sha256::new();
                hasher.update(payload);
                hasher
                    .finalize()
                    .iter()
                    .map(|byte| byte_hex(*byte))
                    .collect::<String>()
            };
            ("sha256", value)
        } else {
            ("md5", String::new())
        };
    let toc = format!(
        "<xar><toc><file id=\"1\"><name>payload</name><type>file</type><data>\
         <offset>0</offset><length>{}</length><size>{}</size>\
         <archived-checksum style=\"{}\">{}</archived-checksum>\
         <extracted-checksum style=\"{}\">{}</extracted-checksum>\
         </data></file></toc></xar>",
        payload.len(),
        payload.len(),
        checksum_style,
        checksum_value,
        extracted_style,
        extracted_value,
    );
    let mut toc_zlib = Vec::new();
    let mut encoder =
        flate2::write::ZlibEncoder::new(&mut toc_zlib, flate2::Compression::default());
    encoder
        .write_all(toc.as_bytes())
        .expect("the fixture TOC compresses");
    encoder.finish().expect("the fixture TOC finishes");
    let mut out = Vec::new();
    out.extend_from_slice(b"xar!");
    out.extend_from_slice(&28u16.to_be_bytes()); // header size
    out.extend_from_slice(&1u16.to_be_bytes()); // version
    out.extend_from_slice(&(toc_zlib.len() as u64).to_be_bytes());
    out.extend_from_slice(&(toc.len() as u64).to_be_bytes());
    out.extend_from_slice(&2u32.to_be_bytes()); // sha256 TOC checksum style
    out.extend_from_slice(&toc_zlib);
    out.extend_from_slice(payload);
    out
}

/// A complete fixture XIP around the given tree: cpio → pbzx (one chunk)
/// → xar with a sha256 archived-checksum, written to `dir/fixture.xip`.
///
/// # Panics
///
/// When the file cannot be written: the fixture builders are test
/// support, a write failure there is a broken environment, not a
/// fixture result.
#[must_use]
pub fn write_sdk_xip(dir: &std::path::Path, tree: &[XipEntry]) -> PathBuf {
    let payload = cpio(tree);
    let bytes = xip(&pbzx(&[&payload]), "sha256");
    let path = dir.join("fixture.xip");
    std::fs::write(&path, &bytes).expect("the fixture xip writes");
    path
}
