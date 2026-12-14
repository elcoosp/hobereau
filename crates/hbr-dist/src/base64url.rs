//! The internal base64url codec (RFC 4648 §5, unpadded) the JWS compact
//! serialization needs: every JWT header, payload and signature rides it.
//! Implemented in-crate rather than pulling a fourth-party codec crate the
//! milestone does not name — the alphabet is 15 lines and the round-trip is
//! pinned by tests.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Encodes `input` as unpadded base64url text.
#[must_use]
pub fn encode(input: &[u8]) -> String {
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let b2 = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(triple >> 18) as usize & 0x3f] as char);
        out.push(ALPHABET[(triple >> 12) as usize & 0x3f] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(triple >> 6) as usize & 0x3f] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[triple as usize & 0x3f] as char);
        }
    }
    out
}

/// Decodes unpadded base64url text; padding characters are rejected so a
/// padded token cannot silently round-trip.
///
/// # Errors
///
/// [`DistError::RequestInvalid`] when the text carries characters outside
/// the base64url alphabet (or padding), or a dangling final character.
pub fn decode(input: &str) -> DistResult<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() / 4 * 3 + 3);
    let mut buffer: u32 = 0;
    let mut bits: u32 = 0;
    for (index, byte) in input.bytes().enumerate() {
        let value = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => {
                return Err(DistError::RequestInvalid {
                    detail: format!(
                        "the base64url text carries padding at byte {index}; JWS segments \
                         are unpadded (RFC 7515 appendix C)"
                    ),
                });
            }
            other => {
                return Err(DistError::RequestInvalid {
                    detail: format!(
                        "the base64url text carries byte {other:#04x} at index {index}, \
                         outside the RFC 4648 section 5 alphabet"
                    ),
                });
            }
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    if bits % 8 == 6 {
        return Err(DistError::RequestInvalid {
            detail: "the base64url text ends with a single dangling character, which \
                     cannot encode a whole byte"
                .to_owned(),
        });
    }
    Ok(out)
}

use crate::error::{DistError, DistResult};

#[cfg(test)]
mod tests {
    use super::{decode, encode};

    #[test]
    fn the_rfc_4648_section_5_vectors_round_trip() {
        // The RFC 4648 §5 test vectors, padding stripped ("" -> "", "f" -> "Zg",
        // "fo" -> "Zm8", "foo" -> "Zm9v", "foob" -> "Zm9vYg", "fooba" ->
        // "Zm9vYmE", "foobar" -> "Zm9vYmFy").
        let vectors: &[(&str, &str)] = &[
            ("", ""),
            ("f", "Zg"),
            ("fo", "Zm8"),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg"),
            ("fooba", "Zm9vYmE"),
            ("foobar", "Zm9vYmFy"),
        ];
        for (plain, encoded) in vectors {
            assert_eq!(&encode(plain.as_bytes()), encoded, "encode {plain:?}");
            assert_eq!(
                decode(encoded).as_deref(),
                Ok(plain.as_bytes()),
                "decode {encoded:?}"
            );
        }
    }

    #[test]
    fn padding_and_foreign_alphabet_bytes_are_rejected() {
        assert!(decode("Zg==").is_err(), "padding is rejected");
        assert!(
            decode("Zm9v+/").is_err(),
            "standard-alphabet bytes are rejected"
        );
        assert!(decode("Z").is_err(), "a dangling character is rejected");
    }
}
