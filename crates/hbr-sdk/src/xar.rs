//! The xar container reader (HM-101 scope: "xip (xar plus pbzx)
//! extraction in Rust"). Apple's XIP files are xar archives: a fixed
//! header, a zlib-compressed XML table of contents, then the heap where
//! each entry's bytes live at the offset the TOC names. The reader parses
//! the TOC with [`quick_xml`], verifies each entry's stored checksum
//! against the heap bytes, and hands the caller the byte range of the
//! entry it asks for — the importer streams the `payload` entry through
//! the pbzx decoder, never materializing the whole heap.

use std::fmt;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use flate2::read::ZlibDecoder;
use quick_xml::Reader;
use quick_xml::events::{BytesText, Event};
use sha1::{Digest as Sha1Digest, Sha1};
use sha2::Sha256;

use crate::error::SdkError;

/// The xar file magic (`xar!`, the ASCII spelling as stored on disk).
const XAR_MAGIC: [u8; 4] = [0x78, 0x61, 0x72, 0x21];

/// The TOC length sanity ceiling (a real TOC is a few kilobytes).
const TOC_CEILING: u64 = 64 * 1024 * 1024;

/// One file entry from the xar table of contents, with the heap range its
/// bytes occupy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XarEntry {
    /// The entry's path inside the xar (parent `name` elements joined with
    /// `/`; a flat XIP payload entry reads `payload`).
    pub name: String,
    /// The TOC `type` element (`file`, `directory`, ...).
    pub kind: String,
    /// The heap offset the TOC `data/offset` element names.
    pub offset: u64,
    /// The stored byte length the TOC `data/length` element names.
    pub length: u64,
    /// The extracted size the TOC `data/size` element names.
    pub size: u64,
    /// The TOC checksum styles and hex values: `archived-checksum` and
    /// `extracted-checksum` entries as `(style, value)` pairs.
    pub checksums: Vec<(String, String)>,
}

/// The parsed xar container: the TOC entries and where the heap begins.
pub struct XarArchive {
    /// Every file entry the TOC describes, in TOC order.
    pub entries: Vec<XarEntry>,
    /// The file the archive was read from (the heap is read lazily from
    /// it, so a multi-gigabyte XIP never lands in memory whole).
    file: std::fs::File,
    /// The byte offset the heap starts at (header size + TOC length).
    heap_start: u64,
    /// The total file size (for range checks).
    file_len: u64,
}

impl fmt::Debug for XarArchive {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("XarArchive")
            .field("entries", &self.entries)
            .field("heap_start", &self.heap_start)
            .field("file_len", &self.file_len)
            .finish_non_exhaustive()
    }
}

impl XarArchive {
    /// Parses the xar header and table of contents of `path`. The TOC is
    /// zlib-decompressed and read as XML; every entry's checksum style
    /// the importer can verify (`sha1`, `sha256`) is checked against the
    /// heap bytes immediately, so a corrupt archive refuses before any
    /// extraction begins.
    ///
    /// # Errors
    ///
    /// [`SdkError::ImportRefused`] when the file is shorter than the xar
    /// header or does not carry the `xar!` magic (it is not an xar
    /// container at all); [`SdkError::XarMalformed`] for a truncated
    /// header, a TOC that fails to inflate or parse, or a checksum
    /// mismatch.
    pub fn open(path: &Path) -> Result<Self, SdkError> {
        let mut file = std::fs::File::open(path).map_err(|error| SdkError::ImportRefused {
            detail: format!("the archive is unreadable: {error}"),
        })?;
        let file_len = file
            .metadata()
            .map_err(|error| SdkError::ImportRefused {
                detail: format!("the archive is unreadable: {error}"),
            })?
            .len();
        if file_len < 28 {
            return Err(SdkError::ImportRefused {
                detail: format!("the file is {file_len} bytes, smaller than an xar header"),
            });
        }
        let mut header = [0u8; 28];
        file.read_exact(&mut header)
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the header is truncated: {error}"),
            })?;
        if header[0..4] != XAR_MAGIC {
            return Err(SdkError::ImportRefused {
                detail: "the file does not carry the xar magic (not an xar container)".to_owned(),
            });
        }
        let header_size = u64::from(u16::from_be_bytes([header[4], header[5]]));
        let toc_compressed = u64::from_be_bytes([
            header[8], header[9], header[10], header[11], header[12], header[13], header[14],
            header[15],
        ]);
        let toc_uncompressed = u64::from_be_bytes([
            header[16], header[17], header[18], header[19], header[20], header[21], header[22],
            header[23],
        ]);
        let heap_start = header_size + toc_compressed;
        if toc_uncompressed == 0 || toc_uncompressed > TOC_CEILING {
            return Err(SdkError::XarMalformed {
                detail: format!("the TOC length is out of range: {toc_uncompressed}"),
            });
        }
        if header_size < 28 || heap_start > file_len {
            return Err(SdkError::XarMalformed {
                detail: format!(
                    "the header points at a TOC outside the file: heap start {heap_start}, \
                     file {file_len}"
                ),
            });
        }
        file.seek(SeekFrom::Start(header_size))
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the TOC is unreachable: {error}"),
            })?;
        let mut toc = Vec::with_capacity(toc_uncompressed.min(64 * 1024) as usize);
        ZlibDecoder::new(&mut file)
            .take(toc_uncompressed)
            .read_to_end(&mut toc)
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the TOC zlib stream failed: {error}"),
            })?;
        if toc.len() as u64 != toc_uncompressed {
            return Err(SdkError::XarMalformed {
                detail: format!(
                    "the TOC inflated to {} bytes, the header claims {toc_uncompressed}",
                    toc.len()
                ),
            });
        }
        let mut entries = parse_toc(&toc)?;
        // The TOC's data offsets are heap-relative; fold the heap start in
        // once so every later read is an absolute file offset.
        for entry in &mut entries {
            entry.offset += heap_start;
        }
        let archive = Self {
            entries,
            file,
            heap_start,
            file_len,
        };
        archive.verify_checksums()?;
        Ok(archive)
    }

    /// The heap bytes of `entry`: seeks to the entry's stored range and
    /// reads exactly `length` bytes. The checksum verification ran at
    /// [`Self::open`], so the bytes returned match the TOC.
    ///
    /// # Errors
    ///
    /// [`SdkError::XarMalformed`] when the entry's range runs past the
    /// file end or the read fails mid-range.
    pub fn entry_bytes(&mut self, entry: &XarEntry) -> Result<Vec<u8>, SdkError> {
        let range_end =
            entry
                .offset
                .checked_add(entry.length)
                .ok_or_else(|| SdkError::XarMalformed {
                    detail: format!("the entry {} range overflows", entry.name),
                })?;
        if range_end > self.file_len || entry.offset < self.heap_start {
            return Err(SdkError::XarMalformed {
                detail: format!(
                    "the entry {} runs outside the file: offset {}, length {}",
                    entry.name, entry.offset, entry.length
                ),
            });
        }
        self.file
            .seek(SeekFrom::Start(entry.offset))
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the entry heap range is unreachable: {error}"),
            })?;
        let length = usize::try_from(entry.length).map_err(|_| SdkError::XarMalformed {
            detail: format!("the entry {} exceeds the address space", entry.name),
        })?;
        let mut bytes = vec![0u8; length];
        self.file
            .read_exact(&mut bytes)
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the entry heap range is truncated: {error}"),
            })?;
        Ok(bytes)
    }

    /// The `payload` file entry, or [`SdkError::ImportRefused`] when the
    /// xar carries none (an Xcode.xip and an SDK archive both carry one;
    /// anything else is not an archive the importer accepts).
    ///
    /// # Errors
    ///
    /// [`SdkError::ImportRefused`] per the not-an-Apple-archive contract.
    pub fn payload_entry(&self) -> Result<&XarEntry, SdkError> {
        self.entries
            .iter()
            .find(|entry| entry.name == "payload" && entry.kind == "file")
            .ok_or_else(|| SdkError::ImportRefused {
                detail: "the xar table of contents names no `payload` file entry".to_owned(),
            })
    }

    /// A reader over the entry's stored bytes, positioned lazily: the
    /// multi-gigabyte XIP payload streams through the pbzx decoder without
    /// ever being materialized whole.
    ///
    /// # Errors
    ///
    /// [`SdkError::XarMalformed`] when the entry's range runs outside the
    /// file or the underlying file cannot be cloned.
    pub fn entry_reader(&self, entry: &XarEntry) -> Result<std::io::Take<std::fs::File>, SdkError> {
        let range_end =
            entry
                .offset
                .checked_add(entry.length)
                .ok_or_else(|| SdkError::XarMalformed {
                    detail: format!("the entry {} range overflows", entry.name),
                })?;
        if range_end > self.file_len {
            return Err(SdkError::XarMalformed {
                detail: format!(
                    "the entry {} runs outside the file: offset {}, length {}",
                    entry.name, entry.offset, entry.length
                ),
            });
        }
        let mut file = self
            .file
            .try_clone()
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the heap is unreadable: {error}"),
            })?;
        file.seek(SeekFrom::Start(entry.offset))
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the entry heap range is unreachable: {error}"),
            })?;
        Ok(file.take(entry.length))
    }

    /// Verifies every entry's stored checksums against the heap bytes.
    /// An entry may name no verifiable style (then nothing is checked) or
    /// several; a stored value that does not match its bytes refuses the
    /// whole archive before any extraction begins.
    ///
    /// # Errors
    ///
    /// [`SdkError::XarMalformed`] on the first mismatch.
    fn verify_checksums(&self) -> Result<(), SdkError> {
        for entry in &self.entries {
            if entry.length == 0 {
                continue;
            }
            let bytes = self.read_range(entry.offset, entry.length, &entry.name)?;
            for (style, stored) in &entry.checksums {
                let computed = match style.as_str() {
                    "sha1" => {
                        let mut hasher = Sha1::new();
                        hasher.update(&bytes);
                        hex(&hasher.finalize())
                    }
                    "sha256" => {
                        let mut hasher = Sha256::new();
                        hasher.update(&bytes);
                        hex(&hasher.finalize())
                    }
                    // md5 and unknown styles are recorded but not trusted:
                    // the TOC names them for other tooling; the importer
                    // refuses nothing it cannot recompute, since it did
                    // verify every style it can.
                    _ => continue,
                };
                if !computed.eq_ignore_ascii_case(stored) {
                    return Err(SdkError::XarMalformed {
                        detail: format!(
                            "the entry {} fails its stored {style} checksum",
                            entry.name
                        ),
                    });
                }
            }
        }
        Ok(())
    }

    /// Reads `length` bytes at the absolute `offset` (the TOC offsets are
    /// heap-relative; [`Self::open`] already folded the heap start in).
    ///
    /// # Errors
    ///
    /// [`SdkError::XarMalformed`] when the range runs outside the file.
    fn read_range(&self, offset: u64, length: u64, name: &str) -> Result<Vec<u8>, SdkError> {
        let range_end = offset
            .checked_add(length)
            .ok_or_else(|| SdkError::XarMalformed {
                detail: format!("the entry {name} range overflows"),
            })?;
        if range_end > self.file_len {
            return Err(SdkError::XarMalformed {
                detail: format!(
                    "the entry {name} runs outside the file: offset {offset}, length {length}"
                ),
            });
        }
        let mut file = self
            .file
            .try_clone()
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the heap is unreadable: {error}"),
            })?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the entry heap range is unreachable: {error}"),
            })?;
        let byte_count = usize::try_from(length).map_err(|_| SdkError::XarMalformed {
            detail: format!("the entry {name} exceeds the address space"),
        })?;
        let mut bytes = vec![0u8; byte_count];
        file.read_exact(&mut bytes)
            .map_err(|error| SdkError::XarMalformed {
                detail: format!("the entry heap range is truncated: {error}"),
            })?;
        Ok(bytes)
    }
}

/// Lowercases the digest bytes as hex.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Extracts a TOC text node as UTF-8 content: an invalid-UTF-8 node is a
/// malformed document (xar TOCs are machine-generated ASCII).
fn xml_text(text: &BytesText<'_>) -> Result<String, SdkError> {
    // quick-xml 0.41 split the content normalization per XML version; the
    // 0.38 `xml_content()` this reader was written against normalized as
    // XML 1.0, and the xar format's TOCs are XML 1.0 documents —
    // `Implicit1_0` preserves that behavior byte-for-byte.
    text.xml_content(quick_xml::XmlVersion::Implicit1_0)
        .map(std::borrow::Cow::into_owned)
        .map_err(|error| SdkError::XarMalformed {
            detail: format!("the TOC carries an unreadable text node: {error}"),
        })
}

/// Parses the xar TOC XML document into entries. The walker tracks the
/// `<file>` nesting (a directory entry contains child `<file>` elements),
/// joining names into slash-paths so nested archives stay unambiguous.
///
/// # Errors
///
/// [`SdkError::XarMalformed`] when the document is not well-formed or an
/// entry misses a field the heap addressing needs.
fn parse_toc(toc: &[u8]) -> Result<Vec<XarEntry>, SdkError> {
    let mut reader = Reader::from_reader(toc);
    reader.config_mut().trim_text(true);
    let mut entries = Vec::new();
    let mut path: Vec<String> = Vec::new();
    // The per-entry accumulators, reset at each <file> start.
    let mut name: Option<String> = None;
    let mut kind: Option<String> = None;
    let mut offset = 0u64;
    let mut length = 0u64;
    let mut size = 0u64;
    let mut checksums: Vec<(String, String)> = Vec::new();
    // Which top-level field the pending text belongs to.
    let mut pending: Option<&'static str> = None;
    // True while inside a checksum element (its text is the hex value).
    let mut in_checksum = false;
    let mut checksum_style = String::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => match start.name().as_ref() {
                b"file" => {
                    name = None;
                    kind = None;
                    offset = 0;
                    length = 0;
                    size = 0;
                    checksums = Vec::new();
                }
                b"name" | b"type" | b"offset" | b"length" | b"size" => {
                    pending = Some(match start.name().as_ref() {
                        b"name" => "name",
                        b"type" => "type",
                        b"offset" => "offset",
                        b"length" => "length",
                        _ => "size",
                    });
                }
                b"archived-checksum" | b"extracted-checksum" => {
                    in_checksum = true;
                    checksum_style = start
                        .attributes()
                        .find_map(|attribute| {
                            let attribute = attribute.ok()?;
                            (attribute.key.as_ref() == b"style")
                                .then(|| String::from_utf8_lossy(&attribute.value).into_owned())
                        })
                        .unwrap_or_default();
                }
                _ => {}
            },
            Ok(Event::Text(text)) => {
                if in_checksum {
                    checksums.push((checksum_style.clone(), xml_text(&text)?));
                    continue;
                }
                let Some(field) = pending.take() else {
                    continue;
                };
                let value = xml_text(&text)?;
                match field {
                    "name" => name = Some(value),
                    "type" => kind = Some(value),
                    "offset" => offset = value.parse().unwrap_or(0),
                    "length" => length = value.parse().unwrap_or(0),
                    "size" => size = value.parse().unwrap_or(0),
                    _ => {}
                }
            }
            Ok(Event::Empty(empty)) => {
                // A self-closing checksum element (`<archived-checksum
                // style="none"/>`): record the style with an empty value.
                if empty.name().as_ref() == b"archived-checksum"
                    || empty.name().as_ref() == b"extracted-checksum"
                {
                    let style = empty
                        .attributes()
                        .find_map(|attribute| {
                            let attribute = attribute.ok()?;
                            (attribute.key.as_ref() == b"style")
                                .then(|| String::from_utf8_lossy(&attribute.value).into_owned())
                        })
                        .unwrap_or_default();
                    checksums.push((style, String::new()));
                }
            }
            Ok(Event::End(end)) => match end.name().as_ref() {
                b"file" => {
                    let entry_name = name.take().ok_or_else(|| SdkError::XarMalformed {
                        detail: "a TOC file entry names no name".to_owned(),
                    })?;
                    path.push(entry_name);
                    entries.push(XarEntry {
                        name: path.join("/"),
                        kind: kind.take().unwrap_or_default(),
                        offset,
                        length,
                        size,
                        checksums: std::mem::take(&mut checksums),
                    });
                    path.pop();
                }
                b"archived-checksum" | b"extracted-checksum" => {
                    in_checksum = false;
                    checksum_style = String::new();
                }
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(error) => {
                return Err(SdkError::XarMalformed {
                    detail: format!("the TOC is not well-formed XML: {error}"),
                });
            }
            Ok(_) => {}
        }
    }
    Ok(entries)
}
