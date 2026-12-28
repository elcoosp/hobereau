//! The pbzx payload decoder (HM-101 scope: "xip (xar plus pbzx)
//! extraction in Rust"). Apple's XIP packaging stores the payload as a
//! pbzx stream: an optional `pbzx` magic header, then a sequence of
//! chunks, each an 8-byte big-endian compressed length, an 8-byte
//! big-endian uncompressed length, and an independently xz-compressed
//! stream of that many bytes. The decoded chunks concatenate to the
//! cpio tree the importer walks. A failing chunk refuses the import —
//! the decoder never skips a chunk it cannot inflate.

use std::io::{Read, Write};

use crate::error::SdkError;

/// The optional `pbzx` magic the file may open with.
const PBZX_MAGIC: [u8; 4] = [0x70, 0x62, 0x7a, 0x78];

/// The bounded inflation sink: a chunk's decoded bytes may never grow
/// past the uncompressed length its header declared, so a small xz bomb
/// cannot expand unbounded in memory.
struct LimitedWriter {
    buf: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl Write for LimitedWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.buf.len() + data.len() > self.limit {
            self.exceeded = true;
            return Err(std::io::Error::other(
                "the chunk expansion past its declared uncompressed length",
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
/// The uncompressed-length sanity ceiling per chunk (a real pbzx chunk is
/// 16 MiB; anything past the ceiling is a corrupt header, not a chunk).
const CHUNK_CEILING: u64 = 256 * 1024 * 1024;

/// Reads the little endianness helper explicitly: pbzx lengths are
/// big-endian.
fn be_u64(bytes: &[u8]) -> u64 {
    let mut array = [0u8; 8];
    array.copy_from_slice(&bytes[..8]);
    u64::from_be_bytes(array)
}

/// Decodes the pbzx stream read from `input`, writing the concatenated
/// chunk contents to `output`, and returns the number of payload bytes
/// written.
///
/// # Errors
///
/// [`SdkError::PayloadCorrupt`] when a chunk header is out of range, a
/// chunk's xz stream fails to decode, or the stream ends mid-header.
pub fn decode(input: &mut impl Read, output: &mut impl Write) -> Result<u64, SdkError> {
    // The magic is optional: modern XIP payloads open with `pbzx` plus a
    // four-byte version field; older packagers started straight at the
    // first chunk header.
    let mut peek = [0u8; 4];
    match input.read_exact(&mut peek) {
        Ok(()) if peek == PBZX_MAGIC => {
            let mut rest = [0u8; 4];
            input
                .read_exact(&mut rest)
                .map_err(|error| SdkError::PayloadCorrupt {
                    detail: format!("the pbzx header is truncated: {error}"),
                })?;
        }
        Ok(()) => {
            // Not the magic: the four bytes are the first half of the
            // first chunk header. Push them back via a cursor wrapper.
            return decode_rest(&mut std::io::Cursor::new(peek).chain(input), output);
        }
        Err(error) => {
            return Err(SdkError::PayloadCorrupt {
                detail: format!("the pbzx stream is empty: {error}"),
            });
        }
    }
    decode_rest(input, output)
}

/// The chunk loop over a positioned reader.
fn decode_rest(input: &mut impl Read, output: &mut impl Write) -> Result<u64, SdkError> {
    let mut written = 0u64;
    let mut header = [0u8; 16];
    loop {
        match input.read_exact(&mut header) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(error) => {
                return Err(SdkError::PayloadCorrupt {
                    detail: format!("the chunk header is unreadable: {error}"),
                });
            }
        }
        let compressed_len = be_u64(&header[..8]);
        let uncompressed_len = be_u64(&header[8..]);
        // A trailing zero pair pads some packagers' output; it carries no
        // payload and ends the stream.
        if compressed_len == 0 && uncompressed_len == 0 {
            break;
        }
        if compressed_len == 0 || compressed_len > CHUNK_CEILING || uncompressed_len > CHUNK_CEILING
        {
            return Err(SdkError::PayloadCorrupt {
                detail: format!(
                    "the chunk header claims {compressed_len} compressed / \
                     {uncompressed_len} uncompressed bytes, past the sanity ceiling"
                ),
            });
        }
        let compressed_len =
            usize::try_from(compressed_len).map_err(|_| SdkError::PayloadCorrupt {
                detail: "the chunk length exceeds the address space".to_owned(),
            })?;
        let uncompressed_len =
            usize::try_from(uncompressed_len).map_err(|_| SdkError::PayloadCorrupt {
                detail: "the chunk length exceeds the address space".to_owned(),
            })?;
        let mut chunk = vec![0u8; compressed_len];
        input
            .read_exact(&mut chunk)
            .map_err(|error| SdkError::PayloadCorrupt {
                detail: format!("the chunk stream is truncated: {error}"),
            })?;
        let mut limited = LimitedWriter {
            buf: Vec::with_capacity(uncompressed_len),
            limit: uncompressed_len,
            exceeded: false,
        };
        lzma_rs::xz_decompress(&mut std::io::Cursor::new(&chunk), &mut limited).map_err(
            |error| SdkError::PayloadCorrupt {
                detail: if limited.exceeded {
                    format!(
                        "chunk {written} exceeds its declared {uncompressed_len} uncompressed                          bytes (parse limit)"
                    )
                } else {
                    format!("chunk {written} failed to decode: {error}")
                },
            },
        )?;
        let inflated = limited.buf;
        if inflated.len() != uncompressed_len {
            return Err(SdkError::PayloadCorrupt {
                detail: format!(
                    "the chunk inflated to {} bytes, its header claims {uncompressed_len}",
                    inflated.len()
                ),
            });
        }
        output
            .write_all(&inflated)
            .map_err(|error| SdkError::ExtractFailed {
                detail: format!("the decoded payload could not be written: {error}"),
            })?;
        written += inflated.len() as u64;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn xz_chunk(payload: &[u8]) -> Vec<u8> {
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(payload), &mut compressed)
            .expect("xz compresses");
        let mut out = Vec::new();
        out.extend_from_slice(&(compressed.len() as u64).to_be_bytes());
        out.extend_from_slice(&(payload.len() as u64).to_be_bytes());
        out.extend_from_slice(&compressed);
        out
    }

    fn framed(chunks: &[&[u8]]) -> Vec<u8> {
        let mut stream = b"pbzx".to_vec();
        stream.extend_from_slice(&[0, 0, 0, 0]);
        for chunk in chunks {
            stream.extend_from_slice(&xz_chunk(chunk));
        }
        stream
    }

    #[test]
    fn decodes_a_magic_framed_stream() {
        let stream = framed(&[b"hello ", b"world"]);
        let mut out = Vec::new();
        let written = decode(&mut stream.as_slice(), &mut out).expect("the stream decodes");
        assert_eq!(out, b"hello world");
        assert_eq!(written, 11);
    }

    #[test]
    fn decodes_a_legacy_stream_without_the_magic() {
        let stream = xz_chunk(b"legacy");
        let mut out = Vec::new();
        let written =
            decode(&mut std::io::Cursor::new(stream), &mut out).expect("the legacy stream decodes");
        assert_eq!(out, b"legacy");
        assert_eq!(written, 6);
    }

    #[test]
    fn a_trailing_zero_pair_ends_the_stream() {
        let mut stream = framed(&[b"x"]);
        stream.extend_from_slice(&[0u8; 16]);
        let mut out = Vec::new();
        let written = decode(&mut stream.as_slice(), &mut out).expect("the padded stream decodes");
        assert_eq!(out, b"x");
        assert_eq!(written, 1);
    }

    #[test]
    fn an_empty_stream_is_corrupt() {
        let mut out = Vec::new();
        let error = decode(&mut &b""[..], &mut out).expect_err("the empty stream refuses");
        assert!(matches!(error, SdkError::PayloadCorrupt { .. }));
    }

    #[test]
    fn an_absurd_chunk_header_refuses() {
        let mut stream = b"pbzx".to_vec();
        stream.extend_from_slice(&[0, 0, 0, 0]);
        stream.extend_from_slice(&(CHUNK_CEILING + 1).to_be_bytes());
        stream.extend_from_slice(&1u64.to_be_bytes());
        let mut out = Vec::new();
        let error = decode(&mut stream.as_slice(), &mut out).expect_err("the ceiling refuses");
        assert!(matches!(error, SdkError::PayloadCorrupt { .. }));
        assert!(
            error.diagnostic().message().contains("sanity ceiling"),
            "the diagnostic names the ceiling: {}",
            error.diagnostic().message()
        );
    }

    #[test]
    fn a_truncated_chunk_refuses() {
        let mut stream = b"pbzx".to_vec();
        stream.extend_from_slice(&[0, 0, 0, 0]);
        stream.extend_from_slice(&4u64.to_be_bytes());
        stream.extend_from_slice(&1u64.to_be_bytes());
        stream.extend_from_slice(&[0u8; 2]);
        let mut out = Vec::new();
        let error = decode(&mut stream.as_slice(), &mut out).expect_err("the truncation refuses");
        assert!(matches!(error, SdkError::PayloadCorrupt { .. }));
    }

    #[test]
    fn a_disagreeing_uncompressed_length_refuses() {
        let mut stream = b"pbzx".to_vec();
        stream.extend_from_slice(&[0, 0, 0, 0]);
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(&mut std::io::Cursor::new(b"tiny"), &mut compressed)
            .expect("xz compresses");
        stream.extend_from_slice(&(compressed.len() as u64).to_be_bytes());
        stream.extend_from_slice(&100u64.to_be_bytes());
        stream.extend_from_slice(&compressed);
        let mut out = Vec::new();
        let error = decode(&mut stream.as_slice(), &mut out).expect_err("the lie refuses");
        assert!(matches!(error, SdkError::PayloadCorrupt { .. }));
    }

    #[test]
    fn an_xz_bomb_refuses_past_its_declared_length() {
        // 1 MiB of zeros compresses to a few hundred bytes; the header
        // declares 16 uncompressed bytes. The decoder must stop at the
        // declared length, not allocate the expansion first.
        let mut stream = b"pbzx".to_vec();
        stream.extend_from_slice(&[0, 0, 0, 0]);
        let mut compressed = Vec::new();
        lzma_rs::xz_compress(
            &mut std::io::Cursor::new(vec![0u8; 1024 * 1024]),
            &mut compressed,
        )
        .expect("xz compresses");
        stream.extend_from_slice(&(compressed.len() as u64).to_be_bytes());
        stream.extend_from_slice(&16u64.to_be_bytes());
        stream.extend_from_slice(&compressed);
        let mut out = Vec::new();
        let error = decode(&mut stream.as_slice(), &mut out).expect_err("the bomb refuses");
        let rendered = error.to_string();
        assert!(
            rendered.contains("declared"),
            "the refusal names the declared-length limit: {rendered}"
        );
    }
}
