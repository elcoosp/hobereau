//! The [`ActionKey`] content-addressed key and its [`KeyPreimage`] — the
//! tagged binary TLV preimage of ADR-0002 (decision D2,
//! docs/ARCHITECTURE.md A.6): "`ActionKey` preimage is a tagged binary TLV
//! with typed `ArgToken`s; JSON exists only as the `explain` rendering".
//!
//! Encoding (schema version 1): a five-byte header (`HBRK` magic + schema
//! version byte) followed by tagged fields, each `tag: u8 | length: u64
//! little-endian | payload`, in canonical order — domain, toolchain
//! fingerprint, SDK fingerprint, argv (typed [`ArgToken`]s), sorted
//! `(PathToken, Digest)` inputs, sorted key-affecting settings. Nested list
//! elements carry `u32` little-endian lengths. There is deliberately no
//! field for absolute paths, mtimes, environment variables, hostnames,
//! usernames, wall-clock values or hash-map iteration order: none of them
//! is representable, so none can enter a key (the A.6 exclusions hold by
//! construction).
//!
//! The key string form `hbr:v1:<domain>:<blake3-hex>` is unchanged from the
//! v1 contract; only the hashed preimage bytes change (ADR-0002 accepts the
//! invalidation of old keys because no persisted cache has shipped).

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use hbr_fs::{Digest, PathToken};

use crate::domain::Domain;
use crate::error::{CasError, CasResult};

/// The TLV stream magic that opens every preimage.
const MAGIC: &[u8; 4] = b"HBRK";

/// The preimage schema version. A bump invalidates every key built under
/// the previous schema (ADR-0002: acceptable while no cache has shipped).
pub const SCHEMA_VERSION: u8 = 1;

/// Field tags of the TLV stream, in canonical emission order.
mod tlv {
    /// The producer domain (canonical lowercase name).
    pub const DOMAIN: u8 = 0x01;
    /// The toolchain fingerprint (UTF-8).
    pub const TOOLCHAIN_FINGERPRINT: u8 = 0x02;
    /// The SDK fingerprint (UTF-8).
    pub const SDK_FINGERPRINT: u8 = 0x03;
    /// The typed argv elements ([`crate::ArgToken`]s).
    pub const ARGV: u8 = 0x04;
    /// The sorted `(PathToken, Digest)` input pairs.
    pub const INPUTS: u8 = 0x05;
    /// The sorted key-affecting settings pairs.
    pub const SETTINGS: u8 = 0x06;
    /// The sorted dependency output digests (HM-15 constructive traces).
    /// Emitted only when non-empty, so every preimage built before HM-15
    /// encodes bit-identically to its HM-14 form (no cache invalidation).
    pub const DEP_OUTPUTS: u8 = 0x07;

    /// Argv element kinds inside the argv payload.
    pub const ARG_LIT: u8 = 0x01;
    /// A validated path token (canonical `@repo/...`, `@cas/...`,
    /// `@sdk/...` or `@toolchain/...` text).
    pub const ARG_PATH: u8 = 0x02;
    /// A CAS-resident input: 32 raw digest bytes.
    pub const ARG_CAS: u8 = 0x03;
    /// An output slot: a `u32` little-endian slot number.
    pub const ARG_OUTPUT_SLOT: u8 = 0x04;
}

/// A content-addressed action key: `hbr:v1:<domain>:<blake3-hex>` (A.6).
/// The digest is the BLAKE3 hash of the binary TLV preimage built by
/// [`KeyBuilder`] and hashed by [`ActionKey::of`]. Absolute paths are
/// typed into [`PathToken`]s before they can exist; mtimes, non-whitelisted
/// env, hostname, username, wall-clock and hash-map iteration order have no
/// field to live in ([`KeyPreimage`] is the closed preimage set).
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ActionKey {
    domain: Domain,
    digest: String,
}

impl ActionKey {
    const PREFIX: &'static str = "hbr:v1:";

    /// Hashes the binary TLV preimage into the resulting key. Infallible:
    /// every preimage field is a validated, hashable type.
    #[must_use]
    pub fn of(preimage: &KeyPreimage) -> Self {
        let digest = blake3::hash(&preimage.encode()).to_hex().to_string();
        ActionKey {
            domain: preimage.domain,
            digest,
        }
    }

    /// The key's domain separator.
    #[must_use]
    pub const fn domain(&self) -> Domain {
        self.domain
    }

    /// The BLAKE3 hex digest (64 lowercase hex characters). This is the
    /// CAS blob name.
    #[must_use]
    pub fn digest_hex(&self) -> &str {
        &self.digest
    }
}

impl fmt::Display for ActionKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}{}:{}", Self::PREFIX, self.domain, self.digest)
    }
}

impl FromStr for ActionKey {
    type Err = CasError;

    /// Parses a key in its canonical `hbr:v1:<domain>:<blake3-hex>` form.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) when the prefix, domain or
    /// digest shape is wrong (the digest must be 64 lowercase hex chars).
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let rest = s
            .strip_prefix(Self::PREFIX)
            .ok_or_else(|| CasError::InvalidKey {
                detail: format!("missing hbr:v1: prefix: {s}"),
            })?;
        let (domain_text, digest) = rest.split_once(':').ok_or_else(|| CasError::InvalidKey {
            detail: format!("missing domain separator: {s}"),
        })?;
        let domain = domain_text.parse()?;
        if digest.len() != 64 || digest.bytes().any(|b| !b.is_ascii_hexdigit()) {
            return Err(CasError::InvalidKey {
                detail: format!("digest must be 64 hex chars: {s}"),
            });
        }
        if digest.bytes().any(|b| b.is_ascii_uppercase()) {
            return Err(CasError::InvalidKey {
                detail: format!("digest must be lowercase hex: {s}"),
            });
        }
        Ok(ActionKey {
            domain,
            digest: digest.to_owned(),
        })
    }
}

/// One typed argv element of a [`KeyPreimage`] (A.6: "argv as typed tokens
/// `Lit | Path | Cas | OutputSlot`"). The type makes non-hermetic argv
/// unrepresentable:
///
/// # Compile-fail contract (HM-09 A3)
///
/// "No constructor accepts an absolute path ..." — a path element arrives
/// only as a validated [`PathToken`], never as a string, so an absolute
/// path has no representable form:
///
/// ```compile_fail
/// // `&str` is not a `PathToken`: an absolute path cannot be smuggled in.
/// let _ = hbr_cas::ArgToken::Path("/absolute/path");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ArgToken {
    /// A literal argument (flags, tool names, rewritten prefix-map flags).
    Lit(String),
    /// A validated hermetic path token (`@repo/...`, `@cas/...`,
    /// `@sdk/...` or `@toolchain/...`).
    Path(PathToken),
    /// A CAS-resident input identified by content digest.
    Cas(Digest),
    /// A declared output slot of the producing action.
    OutputSlot(u32),
}

impl ArgToken {
    /// A literal argument (builder convenience mirroring [`ArgToken::Lit`]).
    #[must_use]
    pub fn lit(text: impl Into<String>) -> Self {
        ArgToken::Lit(text.into())
    }

    /// The kind tag used in the TLV argv payload.
    fn kind(&self) -> u8 {
        match self {
            ArgToken::Lit(_) => tlv::ARG_LIT,
            ArgToken::Path(_) => tlv::ARG_PATH,
            ArgToken::Cas(_) => tlv::ARG_CAS,
            ArgToken::OutputSlot(_) => tlv::ARG_OUTPUT_SLOT,
        }
    }

    /// Appends this element's TLV payload (`kind | u32 length | bytes`).
    fn encode_into(&self, out: &mut Vec<u8>) {
        out.push(self.kind());
        match self {
            ArgToken::Lit(text) => push_len_bytes(out, text.as_bytes()),
            ArgToken::Path(token) => push_len_bytes(out, token.to_string().as_bytes()),
            ArgToken::Cas(digest) => push_len_bytes(out, digest.as_bytes()),
            ArgToken::OutputSlot(slot) => push_len_bytes(out, &slot.to_le_bytes()),
        }
    }
}

/// The closed preimage field set behind one [`ActionKey`] (A.6): schema
/// version, domain, toolchain + SDK fingerprints, typed argv, sorted
/// `(PathToken, Digest)` inputs and explicit key-affecting settings. There
/// is deliberately no field for environment, stat data, absolute paths,
/// host/user identity or wall-clock, so none of those can enter a key.
///
/// Build one through [`KeyBuilder`] (or the [`KeyRewriter`] for raw argv);
/// hash it with [`ActionKey::of`]; render it with [`KeyPreimage::explain`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPreimage {
    domain: Domain,
    schema_version: u8,
    toolchain_fingerprint: String,
    sdk_fingerprint: String,
    argv: Vec<ArgToken>,
    inputs: BTreeMap<PathToken, Digest>,
    settings: BTreeMap<String, String>,
    dep_outputs: BTreeMap<(String, u32), Digest>,
}

impl KeyPreimage {
    /// The canonical binary TLV encoding of this preimage (schema version
    /// 1). Deterministic: field order is fixed, list payloads are sorted
    /// (`BTreeMap`), every integer is little-endian.
    ///
    /// # Panics
    ///
    /// Panics only if a payload length exceeds `u64::MAX` (or a nested
    /// element length exceeds `u32::MAX`) — impossible for any argv, input
    /// set or settings map that fits in addressable memory several times
    /// over; lengths come from `Vec::len`.
    #[must_use]
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(self.schema_version);

        push_field(&mut out, tlv::DOMAIN, self.domain.as_str().as_bytes());
        push_field(
            &mut out,
            tlv::TOOLCHAIN_FINGERPRINT,
            self.toolchain_fingerprint.as_bytes(),
        );
        push_field(
            &mut out,
            tlv::SDK_FINGERPRINT,
            self.sdk_fingerprint.as_bytes(),
        );

        let mut argv = Vec::new();
        push_u32(&mut argv, u32_of(self.argv.len()));
        for element in &self.argv {
            element.encode_into(&mut argv);
        }
        push_field(&mut out, tlv::ARGV, &argv);

        let mut inputs = Vec::new();
        push_u32(&mut inputs, u32_of(self.inputs.len()));
        for (token, digest) in &self.inputs {
            push_len_bytes(&mut inputs, token.to_string().as_bytes());
            inputs.extend_from_slice(digest.as_bytes());
        }
        push_field(&mut out, tlv::INPUTS, &inputs);

        let mut settings = Vec::new();
        push_u32(&mut settings, u32_of(self.settings.len()));
        for (key, value) in &self.settings {
            push_len_bytes(&mut settings, key.as_bytes());
            push_len_bytes(&mut settings, value.as_bytes());
        }
        push_field(&mut out, tlv::SETTINGS, &settings);

        // HM-15 constructive traces: the dependency output digests. The
        // field is emitted only when non-empty (see the tlv::DEP_OUTPUTS
        // note) so preimages without dep outputs keep their HM-14 keys.
        if !self.dep_outputs.is_empty() {
            let mut deps = Vec::new();
            push_u32(&mut deps, u32_of(self.dep_outputs.len()));
            for ((action, slot), digest) in &self.dep_outputs {
                push_len_bytes(&mut deps, action.as_bytes());
                deps.extend_from_slice(&slot.to_le_bytes());
                deps.extend_from_slice(digest.as_bytes());
            }
            push_field(&mut out, tlv::DEP_OUTPUTS, &deps);
        }

        out
    }

    /// The key this preimage hashes to (`hbr:v1:<domain>:<blake3-hex>`).
    #[must_use]
    pub fn key(&self) -> ActionKey {
        ActionKey::of(self)
    }

    /// The producer domain.
    #[must_use]
    pub const fn domain(&self) -> Domain {
        self.domain
    }

    /// The preimage schema version this preimage was built under.
    #[must_use]
    pub const fn schema_version(&self) -> u8 {
        self.schema_version
    }

    /// The toolchain fingerprint.
    #[must_use]
    pub fn toolchain_fingerprint(&self) -> &str {
        &self.toolchain_fingerprint
    }

    /// The SDK fingerprint.
    #[must_use]
    pub fn sdk_fingerprint(&self) -> &str {
        &self.sdk_fingerprint
    }

    /// The typed argv elements, in invocation order.
    #[must_use]
    pub fn argv(&self) -> &[ArgToken] {
        &self.argv
    }

    /// The sorted `(PathToken, Digest)` inputs.
    #[must_use]
    pub const fn inputs(&self) -> &BTreeMap<PathToken, Digest> {
        &self.inputs
    }

    /// The preimage extended with discovered inputs (HM-14 two-level keys,
    /// ADR-0003): the concrete key an action's outputs are cached under is
    /// the declared-input preimage plus every depfile-discovered input.
    /// Inserting a token that is already declared replaces its digest (last
    /// write wins, deterministically, like [`KeyBuilder::input`]); the map
    /// stays sorted, so the encoding stays canonical. Returns a new
    /// preimage; `self` is unchanged.
    #[must_use]
    pub fn with_discovered_inputs(
        mut self,
        discovered: impl IntoIterator<Item = (PathToken, Digest)>,
    ) -> Self {
        for (token, digest) in discovered {
            self.inputs.insert(token, digest);
        }
        self
    }

    /// The preimage extended with dependency output digests (HM-15
    /// constructive traces, A.6: "Keys of dependents are built from the
    /// output digests of their dependencies"): the concrete key a dependent
    /// action's outputs are cached under is its declared preimage plus the
    /// output digest of every declared [`crate::ArgToken`] slot dependency.
    /// Inserting the same `(action, slot)` twice keeps the last digest
    /// (deterministic last write wins); the map stays sorted, so the
    /// encoding stays canonical. Returns a new preimage; `self` is
    /// unchanged.
    #[must_use]
    pub fn with_dep_outputs(mut self, outputs: impl IntoIterator<Item = DepOutput>) -> Self {
        for output in outputs {
            self.dep_outputs
                .insert((output.action, output.slot), output.digest);
        }
        self
    }

    /// The sorted dependency output digests, keyed `(producer id, slot)`.
    #[must_use]
    pub const fn dep_outputs(&self) -> &BTreeMap<(String, u32), Digest> {
        &self.dep_outputs
    }

    /// The sorted key-affecting settings.
    #[must_use]
    pub const fn settings(&self) -> &BTreeMap<String, String> {
        &self.settings
    }

    /// The human-facing JSON rendering of the preimage (A.6: "JSON exists
    /// only as the `explain` rendering" — feeds `why`, HM-31/HM-108).
    #[must_use]
    pub fn explain(&self) -> KeyExplain {
        let argv: Vec<serde_json::Value> = self
            .argv
            .iter()
            .map(|element| match element {
                ArgToken::Lit(text) => serde_json::json!({ "kind": "lit", "value": text }),
                ArgToken::Path(token) => {
                    serde_json::json!({ "kind": "path", "token": token.to_string() })
                }
                ArgToken::Cas(digest) => {
                    serde_json::json!({ "kind": "cas", "digest": digest.to_hex() })
                }
                ArgToken::OutputSlot(slot) => {
                    serde_json::json!({ "kind": "output_slot", "slot": slot })
                }
            })
            .collect();
        let inputs: Vec<serde_json::Value> = self
            .inputs
            .iter()
            .map(|(token, digest)| {
                serde_json::json!({ "token": token.to_string(), "digest": digest.to_hex() })
            })
            .collect();
        let dep_outputs: Vec<serde_json::Value> = self
            .dep_outputs
            .iter()
            .map(|((action, slot), digest)| {
                serde_json::json!({
                    "action": action,
                    "slot": slot,
                    "digest": digest.to_hex(),
                })
            })
            .collect();
        KeyExplain {
            value: serde_json::json!({
                "schema_version": self.schema_version,
                "domain": self.domain.to_string(),
                "toolchain_fingerprint": self.toolchain_fingerprint,
                "sdk_fingerprint": self.sdk_fingerprint,
                "argv": argv,
                "inputs": inputs,
                "settings": self.settings,
                "dep_outputs": dep_outputs,
            }),
        }
    }

    /// Names the first differing preimage field between `self` and `other`
    /// (HM-09 A4), walking the canonical field order — schema version,
    /// domain, toolchain fingerprint, SDK fingerprint, argv (by index),
    /// inputs (by sorted token), settings (by sorted key). Identical
    /// preimages produce [`Option::None`].
    #[must_use]
    pub fn explain_diff(&self, other: &KeyPreimage) -> Option<KeyDiff> {
        if self.schema_version != other.schema_version {
            return Some(KeyDiff::new(
                KeyField::SchemaVersion,
                format!(
                    "schema version {} vs {}",
                    self.schema_version, other.schema_version
                ),
            ));
        }
        if self.domain != other.domain {
            return Some(KeyDiff::new(
                KeyField::Domain,
                format!("{} vs {}", self.domain, other.domain),
            ));
        }
        if self.toolchain_fingerprint != other.toolchain_fingerprint {
            return Some(KeyDiff::new(
                KeyField::ToolchainFingerprint,
                format!(
                    "{:?} vs {:?}",
                    self.toolchain_fingerprint, other.toolchain_fingerprint
                ),
            ));
        }
        if self.sdk_fingerprint != other.sdk_fingerprint {
            return Some(KeyDiff::new(
                KeyField::SdkFingerprint,
                format!("{:?} vs {:?}", self.sdk_fingerprint, other.sdk_fingerprint),
            ));
        }
        diff_argv(&self.argv, &other.argv)
            .or_else(|| diff_inputs(&self.inputs, &other.inputs))
            .or_else(|| diff_settings(&self.settings, &other.settings))
            .or_else(|| diff_dep_outputs(&self.dep_outputs, &other.dep_outputs))
    }
}

/// The human-facing JSON rendering of a [`KeyPreimage`]
/// ([`KeyPreimage::explain`]).
#[derive(Clone, Debug)]
pub struct KeyExplain {
    value: serde_json::Value,
}

impl KeyExplain {
    /// The compact JSON text of the preimage rendering.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) if `serde_json` cannot
    /// serialize the value — impossible for a value built from plain
    /// strings, numbers and `BTreeMap`s; kept for the error contract.
    pub fn to_json_string(&self) -> CasResult<String> {
        serde_json::to_string(&self.value).map_err(|e| CasError::InvalidKey {
            detail: format!("explain serialization failed: {e}"),
        })
    }

    /// The rendered JSON value.
    #[must_use]
    pub const fn value(&self) -> &serde_json::Value {
        &self.value
    }
}

/// One field of a [`KeyPreimage`], named by [`KeyPreimage::explain_diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KeyField {
    /// The schema version byte.
    SchemaVersion,
    /// The producer domain.
    Domain,
    /// The toolchain fingerprint.
    ToolchainFingerprint,
    /// The SDK fingerprint.
    SdkFingerprint,
    /// An argv element, by index.
    Argv {
        /// The index of the first differing element.
        index: usize,
    },
    /// An input pair, by token.
    Inputs {
        /// The token of the first differing input.
        token: String,
    },
    /// A settings entry, by key.
    Settings {
        /// The key of the first differing setting.
        key: String,
    },
    /// A dependency output digest (HM-15), by producer and slot.
    DepOutputs {
        /// The producing action's id.
        action: String,
        /// The declared slot index.
        slot: u32,
    },
}

impl fmt::Display for KeyField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyField::SchemaVersion => f.write_str("schema_version"),
            KeyField::Domain => f.write_str("domain"),
            KeyField::ToolchainFingerprint => f.write_str("toolchain_fingerprint"),
            KeyField::SdkFingerprint => f.write_str("sdk_fingerprint"),
            KeyField::Argv { index } => write!(f, "argv[{index}]"),
            KeyField::Inputs { token } => write!(f, "inputs[{token}]"),
            KeyField::Settings { key } => write!(f, "settings[{key}]"),
            KeyField::DepOutputs { action, slot } => write!(f, "dep_outputs[{action}#{slot}]"),
        }
    }
}

/// The first difference between two preimages, as produced by
/// [`KeyPreimage::explain_diff`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyDiff {
    /// The first differing field, in canonical order.
    pub field: KeyField,
    /// A human-readable description of the difference.
    pub detail: String,
}

impl KeyDiff {
    fn new(field: KeyField, detail: String) -> Self {
        KeyDiff { field, detail }
    }
}

impl fmt::Display for KeyDiff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "first differing preimage field: {}: {}",
            self.field, self.detail
        )
    }
}

/// A one-line description of an argv element for diff details.
fn explain_arg(element: &ArgToken) -> String {
    match element {
        ArgToken::Lit(text) => format!("lit {text:?}"),
        ArgToken::Path(token) => format!("path {token}"),
        ArgToken::Cas(digest) => format!("cas {}", digest.to_hex()),
        ArgToken::OutputSlot(slot) => format!("output slot {slot}"),
    }
}

/// The first argv difference, by index ([`KeyPreimage::explain_diff`]).
fn diff_argv(mine: &[ArgToken], theirs: &[ArgToken]) -> Option<KeyDiff> {
    let longest = mine.len().max(theirs.len());
    for index in 0..longest {
        match (mine.get(index), theirs.get(index)) {
            (Some(this), Some(that)) if this == that => {}
            (Some(this), Some(that)) => {
                return Some(KeyDiff::new(
                    KeyField::Argv { index },
                    format!("{} vs {}", explain_arg(this), explain_arg(that)),
                ));
            }
            (Some(_), None) | (None, Some(_)) => {
                return Some(KeyDiff::new(
                    KeyField::Argv { index },
                    "one preimage ends here".to_owned(),
                ));
            }
            (None, None) => unreachable!("the loop is bounded by the longer argv"),
        }
    }
    None
}

/// The first input difference, by sorted token ([`KeyPreimage::explain_diff`]).
fn diff_inputs(
    mine: &BTreeMap<PathToken, Digest>,
    theirs: &BTreeMap<PathToken, Digest>,
) -> Option<KeyDiff> {
    for (token, this) in mine {
        match theirs.get(token) {
            Some(that) if that == this => {}
            Some(that) => {
                return Some(KeyDiff::new(
                    KeyField::Inputs {
                        token: token.to_string(),
                    },
                    format!("digest {} vs {}", this.to_hex(), that.to_hex()),
                ));
            }
            None => {
                return Some(KeyDiff::new(
                    KeyField::Inputs {
                        token: token.to_string(),
                    },
                    "input missing from the other preimage".to_owned(),
                ));
            }
        }
    }
    for token in theirs.keys() {
        if !mine.contains_key(token) {
            return Some(KeyDiff::new(
                KeyField::Inputs {
                    token: token.to_string(),
                },
                "input missing from this preimage".to_owned(),
            ));
        }
    }
    None
}

/// The first settings difference, by sorted key ([`KeyPreimage::explain_diff`]).
fn diff_settings(
    mine: &BTreeMap<String, String>,
    theirs: &BTreeMap<String, String>,
) -> Option<KeyDiff> {
    for (key, this) in mine {
        match theirs.get(key) {
            Some(that) if that == this => {}
            Some(that) => {
                return Some(KeyDiff::new(
                    KeyField::Settings { key: key.clone() },
                    format!("{this:?} vs {that:?}"),
                ));
            }
            None => {
                return Some(KeyDiff::new(
                    KeyField::Settings { key: key.clone() },
                    "setting missing from the other preimage".to_owned(),
                ));
            }
        }
    }
    for key in theirs.keys() {
        if !mine.contains_key(key) {
            return Some(KeyDiff::new(
                KeyField::Settings { key: key.clone() },
                "setting missing from this preimage".to_owned(),
            ));
        }
    }
    None
}

/// The first differing dependency output digest (HM-15), in sorted
/// `(action, slot)` order — this is the field that names the producer whose
/// changed output re-keyed a dependent.
fn diff_dep_outputs(
    mine: &BTreeMap<(String, u32), Digest>,
    theirs: &BTreeMap<(String, u32), Digest>,
) -> Option<KeyDiff> {
    for (producer, this) in mine {
        match theirs.get(producer) {
            Some(that) if that == this => {}
            Some(that) => {
                return Some(KeyDiff::new(
                    KeyField::DepOutputs {
                        action: producer.0.clone(),
                        slot: producer.1,
                    },
                    format!("{} vs {}", this.to_hex(), that.to_hex()),
                ));
            }
            None => {
                return Some(KeyDiff::new(
                    KeyField::DepOutputs {
                        action: producer.0.clone(),
                        slot: producer.1,
                    },
                    "dep output missing from the other preimage".to_owned(),
                ));
            }
        }
    }
    for producer in theirs.keys() {
        if !mine.contains_key(producer) {
            return Some(KeyDiff::new(
                KeyField::DepOutputs {
                    action: producer.0.clone(),
                    slot: producer.1,
                },
                "dep output missing from this preimage".to_owned(),
            ));
        }
    }
    None
}

/// One dependency output digest (HM-15 constructive traces): the producer
/// action id, the declared slot index it fed, and the BLAKE3 digest of that
/// slot's output payload. The triple is what [`KeyPreimage::with_dep_outputs`]
/// folds into a dependent's key, so early cutoff holds by construction — a
/// byte-identical producer output yields the same dependent key, a changed
/// one re-keys every dependent.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DepOutput {
    /// The producing action's id text (hbr-cas cannot name the graph type).
    pub action: String,
    /// The declared slot index inside the producer's outputs.
    pub slot: u32,
    /// The BLAKE3 digest of the slot's output payload.
    pub digest: Digest,
}

impl DepOutput {
    /// Builds one dependency output digest.
    #[must_use]
    pub fn new(action: impl Into<String>, slot: u32, digest: Digest) -> Self {
        DepOutput {
            action: action.into(),
            slot,
            digest,
        }
    }
}

impl fmt::Display for DepOutput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}#{}={}", self.action, self.slot, self.digest.to_hex())
    }
}

/// Collects a [`KeyPreimage`] field by field (HM-09: "`KeyBuilder` with typed
/// `ArgToken`s so an absolute path cannot be constructed").
///
/// # Compile-fail contract (HM-09 A3)
///
/// "No constructor accepts an absolute path, a parent-dir component, a
/// timestamp type, or an unsorted collection" — paths arrive only as
/// validated [`PathToken`]s (which reject absolute paths and `..`), there
/// is no timestamp-taking constructor and no unsorted-collection
/// constructor (inputs and settings are added pair by pair and sorted by
/// construction):
///
/// ```compile_fail
/// // No timestamp constructor exists: wall-clock data cannot enter a key.
/// let _ = hbr_cas::KeyBuilder::new(hbr_cas::Domain::Clang)
///     .created_at(std::time::SystemTime::now());
/// ```
///
/// ```compile_fail
/// // No unsorted-collection constructor exists: inputs are added pair by
/// // pair, and the preimage stores them in a sorted map.
/// let _ = hbr_cas::KeyBuilder::new(hbr_cas::Domain::Clang)
///     .inputs(std::collections::HashMap::<String, String>::new());
/// ```
#[derive(Clone, Debug)]
pub struct KeyBuilder {
    domain: Domain,
    toolchain_fingerprint: String,
    sdk_fingerprint: String,
    argv: Vec<ArgToken>,
    inputs: BTreeMap<PathToken, Digest>,
    settings: BTreeMap<String, String>,
}

impl KeyBuilder {
    /// Starts a preimage for `domain`.
    #[must_use]
    pub fn new(domain: Domain) -> Self {
        KeyBuilder {
            domain,
            toolchain_fingerprint: String::new(),
            sdk_fingerprint: String::new(),
            argv: Vec::new(),
            inputs: BTreeMap::new(),
            settings: BTreeMap::new(),
        }
    }

    /// Sets the toolchain fingerprint.
    #[must_use]
    pub fn toolchain_fingerprint(mut self, fingerprint: impl Into<String>) -> Self {
        self.toolchain_fingerprint = fingerprint.into();
        self
    }

    /// Sets the SDK fingerprint.
    #[must_use]
    pub fn sdk_fingerprint(mut self, fingerprint: impl Into<String>) -> Self {
        self.sdk_fingerprint = fingerprint.into();
        self
    }

    /// Appends one typed argv element.
    #[must_use]
    pub fn arg(mut self, element: ArgToken) -> Self {
        self.argv.push(element);
        self
    }

    /// Appends several typed argv elements, in order.
    #[must_use]
    pub fn args(mut self, elements: impl IntoIterator<Item = ArgToken>) -> Self {
        self.argv.extend(elements);
        self
    }

    /// Adds one sorted `(PathToken, Digest)` input. Adding the same token
    /// again replaces its digest (last write wins, deterministically).
    #[must_use]
    pub fn input(mut self, token: PathToken, digest: Digest) -> Self {
        self.inputs.insert(token, digest);
        self
    }

    /// Adds one key-affecting setting. Adding the same key again replaces
    /// its value (last write wins, deterministically).
    #[must_use]
    pub fn setting(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.settings.insert(key.into(), value.into());
        self
    }

    /// Finishes the preimage. Infallible: every field is a validated type,
    /// and ordering is enforced by the sorted maps.
    #[must_use]
    pub fn build(self) -> KeyPreimage {
        KeyPreimage {
            domain: self.domain,
            schema_version: SCHEMA_VERSION,
            toolchain_fingerprint: self.toolchain_fingerprint,
            sdk_fingerprint: self.sdk_fingerprint,
            argv: self.argv,
            inputs: self.inputs,
            settings: self.settings,
            dep_outputs: BTreeMap::new(),
        }
    }
}

/// Rewrites raw argv elements into typed [`ArgToken`]s against a worktree
/// root (HM-09: "Rewriter for prefix-map rewriting"). This is the only
/// sanctioned bridge from string argv to the typed preimage:
///
/// - a `<flag>=<path>=<replacement>` prefix-map flag (e.g.
///   `-fdebug-prefix-map=/worktree=@repo`, the A.6 compile flags) has its
///   embedded path rewritten the same way, so the worktree root never
///   enters a preimage through it;
/// - an absolute path under `root` becomes a [`ArgToken::Path`] token;
/// - anything absolute that cannot be rewritten is rejected (HBR-0102);
/// - relative elements pass through as [`ArgToken::Lit`].
#[derive(Clone, Debug)]
pub struct KeyRewriter {
    root: PathBuf,
}

impl KeyRewriter {
    /// A rewriter that normalizes absolute paths against `root`.
    #[must_use]
    pub fn new(root: &Path) -> Self {
        KeyRewriter {
            root: root.to_path_buf(),
        }
    }

    /// Rewrites one argv element into a typed token.
    ///
    /// # Errors
    ///
    /// [`CasError::InvalidKey`] (`HBR-0101`) when a prefix-map flag is
    /// malformed; [`CasError::UnrewritablePath`] (`HBR-0102`) when an
    /// absolute path (or a `..` component) escapes the worktree root.
    pub fn rewrite(&self, element: &str) -> CasResult<ArgToken> {
        if let Some((flag, rest)) = element.split_once('=')
            && flag.starts_with('-')
            && flag.ends_with("prefix-map")
        {
            let (path, replacement) = rest.split_once('=').ok_or_else(|| CasError::InvalidKey {
                detail: format!("prefix-map flag needs <path>=<replacement>: {element}"),
            })?;
            let token = self.rewrite_embedded_path(path)?;
            return Ok(ArgToken::Lit(format!("{flag}={token}={replacement}")));
        }
        // A split prefix-map value (`-file-prefix-map old=new`): the
        // path half normalizes like the embedded spelling.
        if let Some((value, replacement)) = element.split_once('=')
            && Path::new(value).is_absolute()
            && !value.starts_with('-')
        {
            let token = self.rewrite_embedded_path(value)?;
            return Ok(ArgToken::Lit(format!("{token}={replacement}")));
        }
        let path = Path::new(element);
        if !path.is_absolute() {
            return Ok(ArgToken::Lit(element.to_owned()));
        }
        let token =
            PathToken::relative_to(&self.root, path).map_err(|_| CasError::UnrewritablePath {
                path: element.to_owned(),
            })?;
        Ok(ArgToken::Path(token))
    }

    /// Rewrites a whole argv, in order (the common call shape for actions
    /// that still hold string argv).
    ///
    /// # Errors
    ///
    /// As [`KeyRewriter::rewrite`]; the first failing element fails the
    /// whole argv.
    pub fn rewrite_argv(&self, elements: &[String]) -> CasResult<Vec<ArgToken>> {
        elements
            .iter()
            .map(|element| self.rewrite(element))
            .collect()
    }

    /// Normalizes one embedded prefix-map path: the worktree root itself
    /// renders as `@repo` (the token stem), absolute paths under `root`
    /// become tokens, relative paths pass through verbatim.
    fn rewrite_embedded_path(&self, path: &str) -> CasResult<String> {
        let candidate = Path::new(path);
        if candidate == self.root {
            return Ok("@repo".to_owned());
        }
        if candidate.is_absolute() {
            let token = PathToken::relative_to(&self.root, candidate).map_err(|_| {
                CasError::UnrewritablePath {
                    path: path.to_owned(),
                }
            })?;
            return Ok(token.to_string());
        }
        if path.is_empty() {
            return Err(CasError::InvalidKey {
                detail: "prefix-map flag carries an empty path".to_owned(),
            });
        }
        Ok(path.to_owned())
    }
}

/// Appends `tag | u64 LE length | payload` (the ADR-0002 field shape).
fn push_field(out: &mut Vec<u8>, tag: u8, payload: &[u8]) {
    out.push(tag);
    out.extend_from_slice(&u64_of(payload.len()).to_le_bytes());
    out.extend_from_slice(payload);
}

/// Appends `u32 LE length | bytes` (the nested element shape).
fn push_len_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&u32_of(bytes.len()).to_le_bytes());
    out.extend_from_slice(bytes);
}

/// Appends a `u32` little-endian count.
fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// Narrows a payload length to `u64`.
///
/// # Panics
///
/// Panics only when a length exceeds `u64::MAX`, which no addressable
/// payload reaches.
fn u64_of(len: usize) -> u64 {
    u64::try_from(len).expect("payload length fits u64")
}

/// Narrows a payload length to `u32`.
///
/// # Panics
///
/// Panics only when a length exceeds `u32::MAX`, which no single argv
/// element, token string or settings entry reaches (a 4 GiB argv element is
/// not a buildable invocation).
fn u32_of(len: usize) -> u32 {
    u32::try_from(len).expect("nested element length fits u32")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewriter_types_absolute_paths_and_rejects_the_rest() {
        let root = Path::new("/tmp/fake-root");
        let rewriter = KeyRewriter::new(root);
        assert_eq!(
            rewriter
                .rewrite("/tmp/fake-root/src/main.swift")
                .expect("rewritten"),
            ArgToken::Path(PathToken::new("src/main.swift").expect("valid token"))
        );
        assert_eq!(
            rewriter.rewrite("-Onone").expect("flag passes through"),
            ArgToken::Lit("-Onone".to_owned())
        );
        assert_eq!(
            rewriter
                .rewrite("-fdebug-prefix-map=/tmp/fake-root=@repo")
                .expect("rewritten"),
            ArgToken::Lit("-fdebug-prefix-map=@repo=@repo".to_owned()),
            "the A.6 prefix-map flags must not carry the worktree root into a preimage"
        );
        assert_eq!(
            rewriter
                .rewrite("-file-prefix-map=rel/sub=@repo")
                .expect("relative stays"),
            ArgToken::Lit("-file-prefix-map=rel/sub=@repo".to_owned())
        );
        let malformed = rewriter
            .rewrite("-fdebug-prefix-map=only-path")
            .expect_err("missing replacement half");
        assert_eq!(malformed.diagnostic().code().to_string(), "HBR-0101");
        let outside = rewriter.rewrite("/etc/passwd").expect_err("outside root");
        assert_eq!(outside.diagnostic().code().to_string(), "HBR-0102");
        let escaped = rewriter
            .rewrite("/tmp/fake-root/../escapee")
            .expect_err("'..' must not normalize into a token");
        assert_eq!(escaped.diagnostic().code().to_string(), "HBR-0102");
    }

    #[test]
    fn schema_version_constant_matches_the_header_byte() {
        assert_eq!(SCHEMA_VERSION, 1, "the first TLV schema is version 1");
        let preimage = KeyBuilder::new(Domain::Link).build();
        let bytes = preimage.encode();
        assert_eq!(&bytes[0..4], MAGIC);
        assert_eq!(bytes[4], SCHEMA_VERSION);
        // An empty preimage still emits every field, with empty payloads.
        for tag in [tlv::DOMAIN, tlv::ARGV, tlv::INPUTS, tlv::SETTINGS] {
            assert!(
                bytes.windows(1).any(|window| window[0] == tag),
                "field tag {tag:#x} is always emitted"
            );
        }
    }

    #[test]
    fn display_and_fromstr_round_trip_the_canonical_key_form() {
        let preimage = KeyBuilder::new(Domain::Bundle)
            .toolchain_fingerprint("t")
            .build();
        let key = preimage.key();
        let text = key.to_string();
        let parsed: ActionKey = text.parse().expect("canonical text parses");
        assert_eq!(parsed, key);
        assert_eq!(parsed.domain(), Domain::Bundle);

        let uppercase = ActionKey::from_str(&format!("hbr:v1:bundle:{}", "A".repeat(64)))
            .expect_err("uppercase hex is refused");
        assert_eq!(uppercase.diagnostic().code().to_string(), "HBR-0101");
        let short = ActionKey::from_str("hbr:v1:bundle:ab").expect_err("short digest refused");
        assert_eq!(short.diagnostic().code().to_string(), "HBR-0101");
        let prefixless = ActionKey::from_str("bundle:ab").expect_err("prefix required");
        assert_eq!(prefixless.diagnostic().code().to_string(), "HBR-0101");
    }

    #[test]
    fn explain_renders_every_typed_arg_kind() {
        let preimage = KeyBuilder::new(Domain::Scan)
            .arg(ArgToken::lit("-Onone"))
            .arg(ArgToken::Path(
                PathToken::new("src/a.swift").expect("token"),
            ))
            .arg(ArgToken::Cas(Digest::of_bytes(b"cas payload")))
            .arg(ArgToken::OutputSlot(3))
            .build();
        let json = preimage.explain().to_json_string().expect("renders");
        assert!(json.contains("\"kind\":\"lit\""), "{json}");
        assert!(json.contains("\"kind\":\"path\""), "{json}");
        assert!(json.contains("\"kind\":\"cas\""), "{json}");
        assert!(json.contains("\"kind\":\"output_slot\""), "{json}");
        assert!(json.contains("\"slot\":3"), "{json}");
        assert!(json.contains("\"schema_version\":1"), "{json}");
    }

    /// HM-14: `with_discovered_inputs` extends the sorted inputs with
    /// depfile-discovered pairs; the concrete key differs from the declared
    /// pre-key, an equal token replaces its digest, and the encoding stays
    /// canonical (sorted map).
    #[test]
    fn with_discovered_inputs_extends_and_replaces_deterministically() {
        let declared_token = PathToken::new("src/a.c").expect("token");
        let sdk_token = PathToken::sdk("usr/include/assert.h").expect("token");
        let base = KeyBuilder::new(Domain::Clang)
            .input(declared_token.clone(), Digest::of_bytes(b"declared"))
            .build();
        let prekey = base.key();

        let concrete = base
            .clone()
            .with_discovered_inputs([
                (sdk_token.clone(), Digest::of_bytes(b"sdk")),
                (declared_token.clone(), Digest::of_bytes(b"declared")),
            ])
            .key();
        assert_ne!(
            concrete, prekey,
            "discovered inputs change the key even when a digest is unchanged"
        );
        assert_eq!(
            base.clone().with_discovered_inputs([]).key(),
            prekey,
            "no discovered inputs reproduce the declared key exactly"
        );
        // Last write wins at an equal token, deterministically.
        let replaced = base
            .with_discovered_inputs([(declared_token, Digest::of_bytes(b"fresh"))])
            .key();
        assert_ne!(replaced, prekey, "a replaced digest changes the key");
    }

    /// HM-15 constructive traces: `with_dep_outputs` folds the producer
    /// output digests into the key; an empty extension reproduces the
    /// declared key bit-for-bit (the TLV field is emitted only when
    /// non-empty, so HM-14 keys are untouched); last write wins at an equal
    /// `(action, slot)`; `explain` renders the triples and `explain_diff`
    /// names the producer whose digest changed.
    #[test]
    fn with_dep_outputs_extends_and_diffs_deterministically() {
        let base = KeyBuilder::new(Domain::Clang)
            .input(
                PathToken::new("src/a.c").expect("token"),
                Digest::of_bytes(b"declared"),
            )
            .build();
        let declared_key = base.key();

        let trace = base.clone().with_dep_outputs([DepOutput::new(
            "lib",
            0,
            Digest::of_bytes(b"lib out v1"),
        )]);
        assert_ne!(
            trace.key(),
            declared_key,
            "a dep output digest enters the key"
        );
        assert_eq!(
            base.clone().with_dep_outputs([]).key(),
            declared_key,
            "no dep outputs reproduce the declared key exactly (backward compatibility)"
        );
        // The same digests build the same key, whatever the insertion order.
        let reordered = base
            .clone()
            .with_dep_outputs([
                DepOutput::new("lib", 1, Digest::of_bytes(b"slot 1")),
                DepOutput::new("lib", 0, Digest::of_bytes(b"lib out v1")),
            ])
            .with_dep_outputs([DepOutput::new("lib", 0, Digest::of_bytes(b"lib out v1"))]);
        assert_eq!(
            reordered.key(),
            trace
                .clone()
                .with_dep_outputs([DepOutput::new("lib", 1, Digest::of_bytes(b"slot 1"))])
                .key(),
            "sorted (action, slot) order keeps the encoding canonical"
        );
        // Last write wins at an equal (action, slot).
        let replaced =
            trace.with_dep_outputs([DepOutput::new("lib", 0, Digest::of_bytes(b"lib out v2"))]);
        let diff = base.explain_diff(&replaced);
        let diff = diff.expect("the dep output digest differs");
        assert_eq!(
            diff.field,
            KeyField::DepOutputs {
                action: "lib".to_owned(),
                slot: 0,
            },
            "the diff names the producer and slot"
        );
        // The explain rendering carries the structured triple.
        let explained = replaced.explain().to_json_string().expect("json");
        assert!(
            explained.contains(r#""dep_outputs":[{"action":"lib","digest":"#),
            "the explain rendering names the dep outputs: {explained}"
        );
        // A byte-identical producer output yields the same dependent key:
        // the constructive-trace cutoff condition.
        let again = base.clone().with_dep_outputs([DepOutput::new(
            "lib",
            0,
            Digest::of_bytes(b"lib out v1"),
        )]);
        let same_trace =
            base.with_dep_outputs([DepOutput::new("lib", 0, Digest::of_bytes(b"lib out v1"))]);
        assert_eq!(
            again.key(),
            same_trace.key(),
            "cutoff holds by construction"
        );
    }
}
