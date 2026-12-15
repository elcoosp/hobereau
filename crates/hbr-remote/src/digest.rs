//! The REAPI digest-function vocabulary (HM-97, ADR-0030): the
//! `DigestFunction.Value` subset hobereau speaks on the wire, the
//! negotiation decision (BLAKE3 when advertised, else SHA-256) and the
//! REAPI `Digest` wire shape (lowercase hex hash plus byte size).

use sha2::{Digest as _, Sha256};

/// The digest functions hobereau speaks: the REAPI `DigestFunction.Value`
/// subset (SHA256 = 1, BLAKE3 = 9) the client can negotiate (ADR-0030
/// decision 1). Everything else in the enum (MD5, VSO, MURMUR3,
/// SHA256TREE, ...) is outside hobereau's closed set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DigestFunction {
    /// The SHA-256 digest function (REAPI value 1): the fallback every
    /// recorded server family accepts (the ADR-0030 capability table).
    Sha256,
    /// The BLAKE3 digest function (REAPI value 9): preferred, because it
    /// is the local CAS's digest (`hbr_fs::Digest`) and a BLAKE3-negotiated
    /// session needs no re-hash on either side.
    Blake3,
}

impl DigestFunction {
    /// The REAPI `DigestFunction.Value` enum number for the wire.
    #[must_use]
    pub const fn reapi_value(self) -> i32 {
        match self {
            Self::Sha256 => 1,
            Self::Blake3 => 9,
        }
    }

    /// Parses the REAPI `DigestFunction.Value` enum number; `None` for
    /// every value outside hobereau's subset (an unknown advertised value
    /// is skipped by the negotiation, never a guess).
    #[must_use]
    pub fn from_reapi_value(value: i32) -> Option<Self> {
        match value {
            1 => Some(Self::Sha256),
            9 => Some(Self::Blake3),
            _ => None,
        }
    }

    /// The canonical REAPI enum name (`SHA256`, `BLAKE3`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Sha256 => "SHA256",
            Self::Blake3 => "BLAKE3",
        }
    }

    /// Parses the REAPI enum name (the recorded capability fixture's
    /// spelling, ADR-0030).
    #[must_use]
    pub fn parse_name(text: &str) -> Option<Self> {
        match text {
            "SHA256" => Some(Self::Sha256),
            "BLAKE3" => Some(Self::Blake3),
            _ => None,
        }
    }

    /// The negotiation decision (ADR-0030 decision 1, HM-97 A4): BLAKE3
    /// when advertised, else SHA-256, else `None` — the caller surfaces
    /// the empty set as the typed `HBR-1905` refusal.
    #[must_use]
    pub fn negotiate(advertised: &[Self]) -> Option<Self> {
        if advertised.contains(&Self::Blake3) {
            Some(Self::Blake3)
        } else if advertised.contains(&Self::Sha256) {
            Some(Self::Sha256)
        } else {
            None
        }
    }
}

impl std::fmt::Display for DigestFunction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The REAPI `Digest` wire shape: a lowercase hex hash plus the size in
/// bytes. It is the unit every remote key rides (the bazel-remote REST
/// path and the gRPC lane's digest fields alike).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteDigest {
    /// Lowercase hex of the negotiated digest function over the bytes.
    pub hash: String,
    /// The size in bytes.
    pub size: u64,
}

impl RemoteDigest {
    /// Digests `bytes` with `function`.
    #[must_use]
    pub fn of(function: DigestFunction, bytes: &[u8]) -> Self {
        match function {
            DigestFunction::Sha256 => {
                let mut hasher = Sha256::new();
                hasher.update(bytes);
                let out = hasher.finalize();
                Self {
                    hash: to_hex(&out),
                    size: bytes.len() as u64,
                }
            }
            DigestFunction::Blake3 => Self {
                hash: hbr_cas::Digest::of_bytes(bytes).to_hex(),
                size: bytes.len() as u64,
            },
        }
    }
}

/// Lowercase hex (the wire spelling REAPI mandates; keys are text-stable).
#[must_use]
pub fn to_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(HEX[usize::from(byte >> 4)] as char);
        text.push(HEX[usize::from(byte & 0x0F)] as char);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HM-97 A4 (negotiation half): BLAKE3 when advertised, else SHA-256,
    /// else none. The recorded capability table pins the same decision
    /// per server row (the fixture test in `tests/hm97_pins.rs`).
    #[test]
    fn negotiation_prefers_blake3_then_sha256() {
        assert_eq!(DigestFunction::negotiate(&[]), None);
        assert_eq!(
            DigestFunction::negotiate(&[DigestFunction::Sha256]),
            Some(DigestFunction::Sha256)
        );
        assert_eq!(
            DigestFunction::negotiate(&[DigestFunction::Sha256, DigestFunction::Blake3]),
            Some(DigestFunction::Blake3)
        );
        assert_eq!(
            DigestFunction::negotiate(&[DigestFunction::Blake3, DigestFunction::Sha256]),
            Some(DigestFunction::Blake3),
            "BLAKE3 wins wherever advertised, regardless of order"
        );
    }

    /// The REAPI enum numbers and names round-trip through hobereau's
    /// subset; unknown values are skipped, never guessed.
    #[test]
    fn reapi_values_and_names_round_trip() {
        for function in [DigestFunction::Sha256, DigestFunction::Blake3] {
            assert_eq!(
                DigestFunction::from_reapi_value(function.reapi_value()),
                Some(function)
            );
            assert_eq!(
                DigestFunction::parse_name(function.as_str()),
                Some(function)
            );
        }
        assert_eq!(
            DigestFunction::from_reapi_value(3),
            None,
            "MD5 is outside the set"
        );
        assert_eq!(DigestFunction::parse_name("MURMUR3"), None);
        assert_eq!(DigestFunction::Sha256.reapi_value(), 1);
        assert_eq!(DigestFunction::Blake3.reapi_value(), 9);
    }

    /// The REAPI `Digest` wire shape: SHA-256 hashes are 64 lowercase hex
    /// characters; BLAKE3 rides the local CAS identity verbatim.
    #[test]
    fn remote_digest_hashes_per_function() {
        let bytes = b"digest shape bytes";
        let sha = RemoteDigest::of(DigestFunction::Sha256, bytes);
        assert_eq!(sha.hash.len(), 64);
        assert!(
            sha.hash
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
        );
        assert_eq!(sha.size, u64::try_from(bytes.len()).expect("small"));
        let blake = RemoteDigest::of(DigestFunction::Blake3, bytes);
        assert_eq!(blake.hash, hbr_cas::Digest::of_bytes(bytes).to_hex());
        assert_eq!(blake.hash.len(), 64);
    }
}
