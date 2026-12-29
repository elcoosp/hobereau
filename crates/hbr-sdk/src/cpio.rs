//! The cpio tree reader (HM-101 scope: "xip (xar plus pbzx) extraction in
//! Rust"). Apple's XIP payload decodes (pbzx) to a newc-format cpio
//! archive: 110-byte ASCII-hex headers, NUL-padded names, byte bodies,
//! 4-byte alignment throughout. The reader streams entries one at a time
//! — the SDK tree can be tens of gigabytes, so nothing is materialized
//! whole — and refuses the first malformed entry rather than extracting a
//! partial tree.

use std::io::Read;

use crate::error::SdkError;

/// The newc magic (`070701`) and the CRC variant (`070702`) Apple's
/// packagers emit.
const NEWC_MAGICS: [&[u8]; 2] = [b"070701", b"070702"];
/// The trailer name that ends a newc archive.
const TRAILER: &str = "TRAILER!!!";
/// The entry-name ceiling: a 110-byte header cannot make the reader
/// allocate more than this from its name-size field (HM-118 A2).
const MAX_ENTRY_NAME_BYTES: usize = 64 * 1024;
/// The `S_IFMT` mode mask and the file kinds the extractor understands.
const MODE_FORMAT_MASK: u32 = 0o170_000;
const MODE_REGULAR: u32 = 0o100_000;
const MODE_DIRECTORY: u32 = 0o040_000;
const MODE_SYMLINK: u32 = 0o120_000;

/// The kind of filesystem object a cpio entry describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CpioKind {
    /// A regular file; `CpioEntry::data` holds the bytes.
    File,
    /// A directory; `CpioEntry::data` is empty.
    Directory,
    /// A symbolic link; `CpioEntry::data` holds the target path.
    Symlink,
    /// Anything else (devices, fifos, sockets): recorded, never written —
    /// an SDK tree carries none, and copying one would be a silent guess.
    Other,
}

/// Maps a cpio mode word to the entry kind.
#[must_use]
pub fn kind_of(mode: u32) -> CpioKind {
    match mode & MODE_FORMAT_MASK {
        MODE_REGULAR => CpioKind::File,
        MODE_DIRECTORY => CpioKind::Directory,
        MODE_SYMLINK => CpioKind::Symlink,
        _ => CpioKind::Other,
    }
}

/// One cpio entry: the archive-relative path, the mode word, and the body
/// (file bytes, symlink target, or empty for directories).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CpioEntry {
    /// The path as stored in the archive (`./`-prefixed names are the
    /// packager's spelling; the importer normalizes them).
    pub path: String,
    /// The full mode word (type bits plus permissions).
    pub mode: u32,
    /// The body bytes.
    pub data: Vec<u8>,
}

impl CpioEntry {
    /// The entry's filesystem kind.
    #[must_use]
    pub fn kind(&self) -> CpioKind {
        kind_of(self.mode)
    }
}

/// A streaming newc-cpio reader over the decoded pbzx payload.
pub struct CpioReader<R: Read> {
    /// The underlying stream (the pbzx decoder's output file).
    inner: R,
    /// Bytes consumed from the archive start — the alignment counter.
    position: u64,
}

impl<R: Read> CpioReader<R> {
    /// Wraps the payload stream; the archive is assumed to start at
    /// position zero (the pbzx decode output is exactly the cpio file).
    #[must_use]
    pub fn new(inner: R) -> Self {
        Self { inner, position: 0 }
    }

    /// Reads bytes and advances the position counter.
    fn read(&mut self, buf: &mut [u8]) -> Result<(), SdkError> {
        self.inner
            .read_exact(buf)
            .map_err(|error| SdkError::CpioMalformed {
                detail: format!("the archive ends early at byte {}: {error}", self.position),
            })?;
        self.position += buf.len() as u64;
        Ok(())
    }

    /// Reads one byte, or `None` on a clean end-of-stream (a trailer plus
    /// padding ends every well-formed archive).
    fn read_byte(&mut self) -> Result<Option<u8>, SdkError> {
        let mut byte = [0u8; 1];
        match self.inner.read(&mut byte) {
            Ok(0) => Ok(None),
            Ok(_) => {
                self.position += 1;
                Ok(Some(byte[0]))
            }
            Err(error) => Err(SdkError::CpioMalformed {
                detail: format!(
                    "the archive is unreadable at byte {}: {error}",
                    self.position
                ),
            }),
        }
    }

    /// Skips forward until the position lands on a 4-byte boundary.
    fn align(&mut self) -> Result<(), SdkError> {
        while !self.position.is_multiple_of(4) {
            self.read_byte()?.ok_or_else(|| SdkError::CpioMalformed {
                detail: "the archive ends mid-padding".to_owned(),
            })?;
        }
        Ok(())
    }

    /// Reads exactly `len` bytes without sizing a buffer from the
    /// header: the bytes are accumulated as they arrive, so a truncated
    /// stream fails before an oversized allocation can occur.
    fn read_body(&mut self, len: usize, what: &str) -> Result<Vec<u8>, SdkError> {
        let mut data = Vec::new();
        let mut remaining = len;
        let mut chunk = [0u8; 8192];
        while remaining > 0 {
            let want = remaining.min(chunk.len());
            match self.inner.read(&mut chunk[..want]) {
                Ok(0) => {
                    return Err(SdkError::CpioMalformed {
                        detail: format!(
                            "the {what} claims {len} bytes but the archive ends at byte {}                              (parse limit)",
                            self.position
                        ),
                    });
                }
                Ok(read) => {
                    data.extend_from_slice(&chunk[..read]);
                    self.position += read as u64;
                    remaining -= read;
                }
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => {
                    return Err(SdkError::CpioMalformed {
                        detail: format!(
                            "the archive is unreadable at byte {}: {error}",
                            self.position
                        ),
                    });
                }
            }
        }
        Ok(data)
    }

    /// The next entry, or `None` after the trailer (or at a clean
    /// end-of-stream).
    ///
    /// # Errors
    ///
    /// [`SdkError::CpioMalformed`] for a bad magic, a non-hex header
    /// field, a truncated header/name/body, or a missing trailer where
    /// trailing bytes exist.
    pub fn next_entry(&mut self) -> Result<Option<CpioEntry>, SdkError> {
        // A clean EOF between the trailer's padding and the end is legal;
        // a partial header is not.
        let Some(first) = self.read_byte()? else {
            return Ok(None);
        };
        let mut header = [0u8; 110];
        header[0] = first;
        self.read(&mut header[1..])?;
        if !NEWC_MAGICS.contains(&&header[0..6]) {
            return Err(SdkError::CpioMalformed {
                detail: format!(
                    "the header magic is {:?}, not a newc cpio magic",
                    String::from_utf8_lossy(&header[0..6])
                ),
            });
        }
        let hex = &header[6..110];
        let mut fields = [0u32; 13];
        for (index, field) in fields.iter_mut().enumerate() {
            let digits = &hex[index * 8..(index + 1) * 8];
            let digits = std::str::from_utf8(digits).map_err(|error| SdkError::CpioMalformed {
                detail: format!("the header field {index} is not ASCII hex: {error}"),
            })?;
            *field = u32::from_str_radix(digits, 16).map_err(|error| SdkError::CpioMalformed {
                detail: format!("the header field {index} is not hex: {error}"),
            })?;
        }
        let mode = fields[1];
        let file_size = fields[6];
        let name_size = fields[11];
        if name_size == 0 {
            return Err(SdkError::CpioMalformed {
                detail: "the header names a zero-length name".to_owned(),
            });
        }
        let name_len = name_size as usize;
        if name_len > MAX_ENTRY_NAME_BYTES {
            return Err(SdkError::CpioMalformed {
                detail: format!(
                    "the entry name of {name_len} bytes exceeds the {MAX_ENTRY_NAME_BYTES}-byte                      parse limit"
                ),
            });
        }
        let name = self.read_body(name_len, "entry name")?;
        let name = name
            .strip_suffix(&[0u8])
            .ok_or_else(|| SdkError::CpioMalformed {
                detail: "the entry name is not NUL-terminated".to_owned(),
            })?;
        let name = std::str::from_utf8(name).map_err(|error| SdkError::CpioMalformed {
            detail: format!("the entry name is not UTF-8: {error}"),
        })?;
        if name == TRAILER {
            self.align()?;
            return Ok(None);
        }
        self.align()?;
        let data = self.read_body(file_size as usize, "entry body")?;
        self.align()?;
        Ok(Some(CpioEntry {
            path: name.to_owned(),
            mode,
            data,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kind_of_maps_the_mode_format_bits() {
        assert_eq!(kind_of(MODE_REGULAR | 0o644), CpioKind::File);
        assert_eq!(kind_of(MODE_DIRECTORY | 0o755), CpioKind::Directory);
        assert_eq!(kind_of(MODE_SYMLINK | 0o777), CpioKind::Symlink);
        assert_eq!(kind_of(0o010_644), CpioKind::Other, "a fifo is Other");
        assert_eq!(kind_of(0), CpioKind::Other, "no format bits is Other");
    }

    #[test]
    fn an_empty_stream_yields_no_entry() {
        let mut reader = CpioReader::new(std::io::Cursor::new(Vec::new()));
        assert_eq!(
            reader.next_entry().expect("a clean EOF is not an error"),
            None
        );
    }

    /// A 110-byte header whose 13 hex fields are `fields` (each 8 chars)
    /// with `magic` in front.
    fn header(magic: [u8; 6], name_size: u32) -> Vec<u8> {
        let mut out = magic.to_vec();
        for index in 0..13u32 {
            let value = if index == 11 { name_size } else { 0 };
            out.extend_from_slice(format!("{value:08x}").as_bytes());
        }
        out
    }

    #[test]
    fn a_bad_magic_refuses() {
        let mut data = header(*b"070707", 1);
        data.push(0);
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        let error = reader.next_entry().expect_err("the old-c magic refuses");
        assert!(
            matches!(error, SdkError::CpioMalformed { .. }),
            "the bad magic is a cpio refusal: {error:?}"
        );
    }

    #[test]
    fn a_non_hex_header_field_refuses() {
        let mut data = header(*b"070701", 1);
        data[6] = b'z';
        data.push(0);
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        let error = reader.next_entry().expect_err("the non-hex field refuses");
        assert!(matches!(error, SdkError::CpioMalformed { .. }));
    }

    #[test]
    fn a_zero_length_name_refuses() {
        let data = header(*b"070701", 0);
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        let error = reader
            .next_entry()
            .expect_err("the zero-length name refuses");
        assert!(
            matches!(error, SdkError::CpioMalformed { .. }),
            "the zero-length name is a cpio refusal: {error:?}"
        );
    }

    #[test]
    fn a_trailer_ends_the_stream() {
        let name = b"TRAILER!!!\0";
        let mut data = header(
            *b"070701",
            u32::try_from(name.len()).expect("the name fits"),
        );
        data.extend_from_slice(name);
        while !data.len().is_multiple_of(4) {
            data.push(0);
        }
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        assert_eq!(
            reader.next_entry().expect("the trailer is a clean end"),
            None
        );
    }

    fn header_with(name_size: u32, file_size: u32) -> Vec<u8> {
        let mut out = header(*b"070701", name_size);
        let field6 = 6 + 6 * 8;
        out[field6..field6 + 8].copy_from_slice(format!("{file_size:08x}").as_bytes());
        out
    }

    #[test]
    fn an_oversized_entry_name_refuses_before_allocation() {
        // A 128 KiB name is past the entry-name limit: the header is
        // only 110 bytes, so the claim must refuse before any buffer is
        // sized from it.
        let data = header_with(128 * 1024, 0);
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        let error = reader
            .next_entry()
            .expect_err("the oversized name refuses typed");
        let rendered = error.to_string();
        assert!(
            rendered.contains("parse limit"),
            "the refusal names the parse limit: {rendered}"
        );
    }

    #[test]
    fn an_entry_body_longer_than_the_stream_refuses_typed() {
        // A 100 MB body claim over a stream that ends right after the
        // name: the reader must not size a buffer from the header.
        let name = b"x\0";
        let mut data = header_with(u32::try_from(name.len()).expect("fits"), 100_000_000);
        data.extend_from_slice(name);
        let mut reader = CpioReader::new(std::io::Cursor::new(data));
        let error = reader
            .next_entry()
            .expect_err("the body claim runs past the stream");
        let rendered = error.to_string();
        assert!(
            rendered.contains("parse limit"),
            "the refusal names the parse limit: {rendered}"
        );
    }
}
