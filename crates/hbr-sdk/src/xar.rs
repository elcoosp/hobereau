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
    /// The `<data>` block's `archived-checksum` entries as `(style, hex)`
    /// pairs: the checksum over the stored heap bytes.
    pub checksums: Vec<(String, String)>,
    /// The `<data>` block's `extracted-checksum` entries as
    /// `(style, hex)` pairs: the checksum over the decoded bytes, which
    /// equals [`Self::checksums`] only for a stored-raw entry.
    pub extracted_checksums: Vec<(String, String)>,
    /// The `<data>` block's `<encoding style="...">` attribute when the
    /// TOC names one (`application/octet-stream` for stored bytes,
    /// `application/x-gzip` for a compressed entry, ...). Real `xar`
    /// output always writes the element; `None` means the TOC carried
    /// none (the fixture builder's minimal TOC).
    pub encoding: Option<String>,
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

    /// The payload file entry, or [`SdkError::ImportRefused`] when the
    /// xar carries none. An SDK archive (and the fixture grammar) names
    /// the entry `payload`; a real `Xcode.xip` names it `Content` — both
    /// are the pbzx stream the importer decodes, and the first one found
    /// wins. Anything else is not an archive the importer accepts.
    ///
    /// # Errors
    ///
    /// [`SdkError::ImportRefused`] per the not-an-Apple-archive contract.
    pub fn payload_entry(&self) -> Result<&XarEntry, SdkError> {
        ["payload", "Content"]
            .into_iter()
            .find_map(|name| {
                self.entries
                    .iter()
                    .find(|entry| entry.name == name && entry.kind == "file")
            })
            .ok_or_else(|| SdkError::ImportRefused {
                detail: "the xar table of contents names no `payload` or `Content` file entry"
                    .to_owned(),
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
    /// whole archive before any extraction begins. An `archived-checksum`
    /// is over the stored bytes; an `extracted-checksum` is over the
    /// decoded bytes and is only comparable to the stored range when the
    /// entry is stored raw (a compressed entry's extracted checksum is
    /// checked by the decoder that decompresses it, not here).
    ///
    /// # Errors
    ///
    /// [`SdkError::XarMalformed`] on the first mismatch.
    fn verify_checksums(&self) -> Result<(), SdkError> {
        for entry in &self.entries {
            if entry.length == 0 {
                continue;
            }
            let stored_raw = entry
                .encoding
                .as_deref()
                .is_none_or(|encoding| matches!(encoding, "application/octet-stream" | "none"));
            let bytes = self.read_range(entry.offset, entry.length, &entry.name)?;
            let archived = entry
                .checksums
                .iter()
                .map(|(style, stored)| (style, stored, "archived-checksum"));
            let extracted = entry
                .extracted_checksums
                .iter()
                // A compressed entry's extracted checksum is over the
                // decoded bytes: the stored range cannot match it, and
                // the importer refuses a compressed payload anyway.
                .filter(|_| stored_raw)
                .map(|(style, stored)| (style, stored, "extracted-checksum"));
            for (style, stored, kind) in archived.chain(extracted) {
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
                            "the entry {} fails its stored {kind} ({style})",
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

/// The `style` attribute of a TOC element (`<encoding style="...">`,
/// `<archived-checksum style="...">`), or an empty string when absent.
fn style_attribute(element: &quick_xml::events::BytesStart<'_>) -> String {
    element
        .attributes()
        .find_map(|attribute| {
            let attribute = attribute.ok()?;
            (attribute.key.as_ref() == b"style")
                .then(|| String::from_utf8_lossy(&attribute.value).into_owned())
        })
        .unwrap_or_default()
}

/// One open `<file>` frame while the TOC is parsed. Real `xar` TOCs nest
/// `<file>` elements (directories contain their children) and carry
/// `<ea>` extended-attribute blocks whose `<name>`, `<size>`, `<offset>`,
/// `<length>` and checksum elements share tag names with the entry's own
/// fields — the frame records which section is open so the extended
/// attribute never overwrites the entry's identity or data checksums.
/// The TOC section a `<file>` frame is currently inside.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TocSection {
    /// The entry's own fields (`<name>`, `<type>`).
    #[default]
    Fields,
    /// The `<data>` block (the entry's heap range and checksums).
    Data,
    /// An `<ea>` extended-attribute block (ignored).
    Ea,
}

/// The checksum element a `<data>` block currently has open.
#[derive(Clone, Debug)]
struct OpenChecksum {
    /// True for `<extracted-checksum>`, false for `<archived-checksum>`.
    extracted: bool,
    /// The element's `style` attribute.
    style: String,
}

/// One open `<file>` frame while the TOC is parsed.
#[derive(Default)]
struct TocFrame {
    /// The entry's own `<name>` (not an `<ea>`'s `<name>`).
    name: Option<String>,
    /// The entry's `<type>` (`file`, `directory`, ...).
    kind: Option<String>,
    /// The `<data>` block's `<offset>`.
    offset: u64,
    /// The `<data>` block's `<length>`.
    length: u64,
    /// The `<data>` block's `<size>`.
    size: u64,
    /// The `<data>` block's archived checksum pairs.
    checksums: Vec<(String, String)>,
    /// The `<data>` block's extracted checksum pairs.
    extracted_checksums: Vec<(String, String)>,
    /// The `<data>` block's `<encoding style="...">` attribute.
    encoding: Option<String>,
    /// The section the frame is currently inside.
    section: TocSection,
    /// Which text field a pending text node belongs to.
    pending: Option<&'static str>,
    /// The open `<data>` checksum element, when one is being read.
    open_checksum: Option<OpenChecksum>,
}

impl TocFrame {
    /// Records one checksum pair in the archived or extracted list.
    fn push_checksum(&mut self, value: String) {
        let Some(open) = self.open_checksum.take() else {
            return;
        };
        let pair = (open.style, value);
        if open.extracted {
            self.extracted_checksums.push(pair);
        } else {
            self.checksums.push(pair);
        }
    }
}

/// Parses the xar TOC XML document into entries. The walker tracks the
/// `<file>` nesting (a directory entry contains child `<file>` elements),
/// joining names into slash-paths so nested archives stay unambiguous.
/// Only the entry's own `<name>`/`<type>` and its `<data>` block feed the
/// entry; an `<ea>` extended attribute is not part of the extracted
/// tree and its fields are ignored.
///
/// # Errors
///
/// [`SdkError::XarMalformed`] when the document is not well-formed, an
/// entry misses a field the heap addressing needs, or a `</file>` closes
/// no open entry.
fn parse_toc(toc: &[u8]) -> Result<Vec<XarEntry>, SdkError> {
    let mut reader = Reader::from_reader(toc);
    reader.config_mut().trim_text(true);
    let mut entries = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut frames: Vec<TocFrame> = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                let tag = start.name();
                if tag.as_ref() == b"file" {
                    frames.push(TocFrame::default());
                    continue;
                }
                let Some(frame) = frames.last_mut() else {
                    continue;
                };
                let in_data = frame.section == TocSection::Data;
                match tag.as_ref() {
                    b"data" => {
                        frame.section = TocSection::Data;
                        frame.pending = None;
                    }
                    b"ea" => {
                        frame.section = TocSection::Ea;
                        frame.pending = None;
                    }
                    b"name" if frame.section == TocSection::Fields => {
                        frame.pending = Some("name");
                    }
                    b"type" if frame.section == TocSection::Fields => {
                        frame.pending = Some("type");
                    }
                    b"offset" | b"length" | b"size" if in_data => {
                        frame.pending = Some(match tag.as_ref() {
                            b"offset" => "offset",
                            b"length" => "length",
                            _ => "size",
                        });
                    }
                    b"archived-checksum" | b"extracted-checksum" if in_data => {
                        frame.open_checksum = Some(OpenChecksum {
                            extracted: tag.as_ref() == b"extracted-checksum",
                            style: style_attribute(&start),
                        });
                    }
                    b"encoding" if in_data => {
                        let style = style_attribute(&start);
                        if !style.is_empty() {
                            frame.encoding = Some(style);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(text)) => {
                let Some(frame) = frames.last_mut() else {
                    continue;
                };
                if frame.open_checksum.is_some() {
                    let value = xml_text(&text)?;
                    frame.push_checksum(value);
                    continue;
                }
                let Some(field) = frame.pending.take() else {
                    continue;
                };
                let value = xml_text(&text)?;
                match field {
                    "name" => {
                        // The name is on the path while the entry's child
                        // `<file>` elements are parsed, so nested entries
                        // join their ancestors' names.
                        path.push(value.clone());
                        frame.name = Some(value);
                    }
                    "type" => frame.kind = Some(value),
                    "offset" => frame.offset = value.parse().unwrap_or(0),
                    "length" => frame.length = value.parse().unwrap_or(0),
                    "size" => frame.size = value.parse().unwrap_or(0),
                    _ => {}
                }
            }
            Ok(Event::Empty(empty)) => {
                let Some(frame) = frames.last_mut() else {
                    continue;
                };
                if frame.section != TocSection::Data {
                    continue;
                }
                match empty.name().as_ref() {
                    b"archived-checksum" | b"extracted-checksum" => {
                        // A self-closing checksum element (`<archived-checksum
                        // style="none"/>`): record the style with an empty value.
                        frame.open_checksum = Some(OpenChecksum {
                            extracted: empty.name().as_ref() == b"extracted-checksum",
                            style: style_attribute(&empty),
                        });
                        frame.push_checksum(String::new());
                    }
                    b"encoding" => {
                        let style = style_attribute(&empty);
                        if !style.is_empty() {
                            frame.encoding = Some(style);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(end)) => match end.name().as_ref() {
                b"file" => {
                    let frame = frames.pop().ok_or_else(|| SdkError::XarMalformed {
                        detail: "a TOC </file> closes no open entry".to_owned(),
                    })?;
                    if frame.name.is_none() {
                        return Err(SdkError::XarMalformed {
                            detail: "a TOC file entry names no name".to_owned(),
                        });
                    }
                    entries.push(XarEntry {
                        name: path.join("/"),
                        kind: frame.kind.unwrap_or_default(),
                        offset: frame.offset,
                        length: frame.length,
                        size: frame.size,
                        checksums: frame.checksums,
                        extracted_checksums: frame.extracted_checksums,
                        encoding: frame.encoding,
                    });
                    path.pop();
                }
                b"data" | b"ea" => {
                    if let Some(frame) = frames.last_mut() {
                        frame.section = TocSection::Fields;
                        frame.open_checksum = None;
                    }
                }
                b"archived-checksum" | b"extracted-checksum" => {
                    if let Some(frame) = frames.last_mut() {
                        frame.open_checksum = None;
                    }
                }
                b"name" | b"type" | b"offset" | b"length" | b"size" => {
                    if let Some(frame) = frames.last_mut() {
                        frame.pending = None;
                    }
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
    if !frames.is_empty() {
        return Err(SdkError::XarMalformed {
            detail: "the TOC ends with an unclosed <file> entry".to_owned(),
        });
    }
    Ok(entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_minimal_fixture_toc() {
        let toc = br#"<xar><toc><file id="1"><name>payload</name><type>file</type><data>
            <offset>0</offset><length>4</length><size>4</size>
            <archived-checksum style="sha256">aa</archived-checksum>
            <extracted-checksum style="sha256">bb</extracted-checksum>
            </data></file></toc></xar>"#;
        let entries = parse_toc(toc).expect("the TOC parses");
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.name, "payload");
        assert_eq!(entry.kind, "file");
        assert_eq!(entry.offset, 0);
        assert_eq!(entry.length, 4);
        assert_eq!(entry.size, 4);
        assert_eq!(
            entry.checksums,
            vec![("sha256".to_owned(), "aa".to_owned())]
        );
        assert_eq!(
            entry.extracted_checksums,
            vec![("sha256".to_owned(), "bb".to_owned())]
        );
        assert_eq!(entry.encoding, None);
    }

    #[test]
    fn an_extended_attribute_never_overwrites_the_entry() {
        // The real xar TOC shape (`/usr/bin/xar -cf`): an <ea> block
        // precedes <data>, carries its own <name>, size/offset/length and
        // checksums, and must not feed the entry's identity or data.
        let toc = br#"<xar><toc>
            <checksum style="sha1"><size>20</size><offset>0</offset></checksum>
            <file id="1">
              <name>Content</name>
              <type>file</type>
              <ea id="0">
                <name>com.apple.provenance</name>
                <archived-checksum style="sha1">ea-archived</archived-checksum>
                <extracted-checksum style="sha1">ea-extracted</extracted-checksum>
                <encoding style="application/x-gzip"/>
                <size>11</size><offset>20</offset><length>19</length>
              </ea>
              <data>
                <archived-checksum style="sha1">data-archived</archived-checksum>
                <extracted-checksum style="sha1">data-extracted</extracted-checksum>
                <encoding style="application/octet-stream"/>
                <size>23</size><offset>39</offset><length>31</length>
              </data>
            </file>
          </toc></xar>"#;
        let entries = parse_toc(toc).expect("the TOC parses");
        assert_eq!(entries.len(), 1);
        let entry = &entries[0];
        assert_eq!(entry.name, "Content");
        assert_eq!(entry.kind, "file");
        assert_eq!(entry.offset, 39);
        assert_eq!(entry.length, 31);
        assert_eq!(entry.size, 23);
        assert_eq!(
            entry.checksums,
            vec![("sha1".to_owned(), "data-archived".to_owned())]
        );
        assert_eq!(
            entry.extracted_checksums,
            vec![("sha1".to_owned(), "data-extracted".to_owned())]
        );
        assert_eq!(entry.encoding.as_deref(), Some("application/octet-stream"));
    }

    #[test]
    fn nested_directories_join_their_path() {
        let toc = br#"<xar><toc>
            <file id="1"><name>tree</name><type>directory</type>
              <file id="2"><name>sub</name><type>directory</type>
                <file id="3"><name>b.txt</name><type>file</type>
                  <data><offset>10</offset><length>3</length><size>3</size></data>
                </file>
              </file>
            </file>
            <file id="4"><name>a.txt</name><type>file</type>
              <data><offset>20</offset><length>3</length><size>3</size></data>
            </file>
          </toc></xar>"#;
        let entries = parse_toc(toc).expect("the TOC parses");
        let names: Vec<(&str, &str)> = entries
            .iter()
            .map(|entry| (entry.name.as_str(), entry.kind.as_str()))
            .collect();
        assert_eq!(
            names,
            vec![
                ("tree/sub/b.txt", "file"),
                ("tree/sub", "directory"),
                ("tree", "directory"),
                ("a.txt", "file"),
            ],
            "nested entries carry their ancestor path"
        );
    }

    #[test]
    fn a_self_closing_checksum_records_an_empty_value() {
        let toc = br#"<xar><toc><file><name>payload</name><type>file</type><data>
            <offset>0</offset><length>1</length><size>1</size>
            <archived-checksum style="none"/>
            </data></file></toc></xar>"#;
        let entries = parse_toc(toc).expect("the TOC parses");
        assert_eq!(
            entries[0].checksums,
            vec![("none".to_owned(), String::new())]
        );
    }

    #[test]
    fn a_nameless_file_entry_is_malformed() {
        let toc = br#"<xar><toc><file id="1"><type>file</type></file></toc></xar>"#;
        let error = parse_toc(toc).expect_err("the nameless entry refuses");
        assert!(
            matches!(error, SdkError::XarMalformed { .. }),
            "the refusal is a xar malformation: {error:?}"
        );
    }

    #[test]
    fn malformed_xml_is_a_xar_malformed() {
        let error =
            parse_toc(b"<xar><toc><file><name>x</name>").expect_err("the truncated XML refuses");
        assert!(matches!(error, SdkError::XarMalformed { .. }));
    }

    #[test]
    fn an_unbalanced_file_close_is_malformed() {
        let error =
            parse_toc(b"<xar><toc></file></toc></xar>").expect_err("the stray close refuses");
        assert!(matches!(error, SdkError::XarMalformed { .. }));
    }

    #[test]
    fn an_unclosed_file_entry_is_malformed() {
        let error = parse_toc(b"<xar><toc><file><name>payload</name></file><file>")
            .expect_err("the unclosed entry refuses");
        assert!(matches!(error, SdkError::XarMalformed { .. }));
    }
}
