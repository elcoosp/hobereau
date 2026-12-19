//! The per-repo action-record store and the rebuild-reason model (HM-15,
//! docs/ARCHITECTURE.md A.6/A.11): every executed action's state is
//! persisted under `.hobereau/state/graph.v1` as a versioned,
//! checksum-framed record set, and every executed action's run is explained
//! by a [`Reason`] (A3: "Every executed action carries a Reason; ...").
//!
//! The frame format mirrors the HM-04 [`hbr_fs::StatCache`] store: magic,
//! schema version, count, sorted records, BLAKE3 checksum over the payload,
//! atomic write. Corruption or a schema mismatch is never trusted (A4):
//! the load degrades to an empty record set plus a diagnostic, and the
//! build rebuilds the state from what the cache and the actions actually
//! produce. Garbage collection happens on save: the caller persists exactly
//! the records of the graph it ran, so records of removed actions drop.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use blake3::hash as blake3_hash;
use hbr_diag::Diagnostic;

use crate::action::ActionId;
use crate::error::GraphError;

/// The frame magic: "hobereau state, graph records, schema 1".
const MAGIC: &[u8; 8] = b"HBRSG001";

/// The record-set schema version. A bump invalidates every stored record
/// set (A4: a schema-mismatched state is discarded, never trusted).
/// Version 2 (HM-41) added the recorded `cost_ms` per action, the source
/// of the critical-path priority from recorded costs.
const FORMAT_VERSION: u32 = 2;

/// Why one executed action ran (HM-15 scope). The variants are the plan's
/// list; [`Reason::derive`] computes the state-derived ones deterministically
/// and the cache-derived ones (`ManifestMiss`, `CacheMiss`) come from the
/// lookup outcome the scheduler observed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reason {
    /// No record existed for the action: its first build.
    FirstBuild,
    /// A declared input's digest changed; the token names the input and
    /// `old`/`new` are the previous and current BLAKE3 digests (A3).
    InputChanged {
        /// The changed input, as token text (`@repo/src/foo.c`).
        token: String,
        /// The digest the previous record held.
        old: String,
        /// The digest the current build computed.
        new: String,
    },
    /// The declared identity changed outside the toolchain fingerprint and
    /// the declared inputs: argv, key-affecting settings, or the SDK
    /// fingerprint (everything else the declared key hashes).
    ArgvChanged,
    /// The toolchain fingerprint changed.
    ToolchainChanged,
    /// A dependency's output digest changed; the field names the producer.
    DepOutputChanged {
        /// The producer whose output digest differs.
        action: String,
    },
    /// Discovered-input manifests existed for the trace key but none
    /// verified (a depfile-discovered dependency changed).
    ManifestMiss,
    /// Nothing verified and no manifest candidate existed (plain cache
    /// miss, or the cache was cleaned).
    CacheMiss,
    /// The caller forced the action onto this build (cache bypassed).
    Forced,
}

impl Reason {
    /// The stable kind tag the journal event carries (`first_build`,
    /// `input_changed`, ...).
    #[must_use]
    pub fn kind(&self) -> &'static str {
        match self {
            Reason::FirstBuild => "first_build",
            Reason::InputChanged { .. } => "input_changed",
            Reason::ArgvChanged => "argv_changed",
            Reason::ToolchainChanged => "toolchain_changed",
            Reason::DepOutputChanged { .. } => "dep_output_changed",
            Reason::ManifestMiss => "manifest_miss",
            Reason::CacheMiss => "cache_miss",
            Reason::Forced => "forced",
        }
    }

    /// Derives the state-derived reason for an action about to run (HM-15
    /// A3), or `None` when the state sees no change at all — the caller
    /// then reports the cache-derived reason (`ManifestMiss` when
    /// discovered-input manifests existed but did not verify,
    /// [`Reason::CacheMiss`] otherwise).
    ///
    /// Precedence, deterministic and documented: a missing record is
    /// [`Reason::FirstBuild`]; then the toolchain fingerprint, then the
    /// declared inputs (sorted token order), then the dependency output
    /// digests (sorted producer order), then the declared identity
    /// ([`Reason::ArgvChanged`]). Inputs beat the declared key because the
    /// key covers both: a content change must name its token. For an
    /// action without a preimage any declared-key change reports
    /// [`Reason::ArgvChanged`] — the key's internals are not observable
    /// behind the HM-13 seam.
    #[must_use]
    pub fn derive(
        previous: Option<&ActionRecord>,
        declared_key: &str,
        trace: Option<&hbr_cas::KeyPreimage>,
        dep_outputs: &[(String, u32, String)],
    ) -> Option<Reason> {
        let Some(previous) = previous else {
            return Some(Reason::FirstBuild);
        };
        if let Some(trace) = trace {
            if previous.toolchain != trace.toolchain_fingerprint() {
                return Some(Reason::ToolchainChanged);
            }
            let current_inputs: BTreeMap<String, String> = trace
                .inputs()
                .iter()
                .map(|(token, digest)| (token.to_string(), digest.to_hex()))
                .collect();
            for (token, digest) in &current_inputs {
                let old = previous.inputs.get(token);
                if old.map(String::as_str) != Some(digest.as_str()) {
                    return Some(Reason::InputChanged {
                        token: token.clone(),
                        old: old.cloned().unwrap_or_else(|| "absent".to_owned()),
                        new: digest.clone(),
                    });
                }
            }
            for (token, old) in &previous.inputs {
                if !current_inputs.contains_key(token) {
                    return Some(Reason::InputChanged {
                        token: token.clone(),
                        old: old.clone(),
                        new: "absent".to_owned(),
                    });
                }
            }
            for ((action, slot), digest) in &previous.dep_outputs {
                let current = dep_outputs
                    .iter()
                    .find(|(name, current_slot, _)| name == action && current_slot == slot)
                    .map(|(_, _, hex)| hex.as_str());
                if current != Some(digest.as_str()) {
                    return Some(Reason::DepOutputChanged {
                        action: action.clone(),
                    });
                }
            }
            for (name, slot, digest) in dep_outputs {
                let previous_digest = previous
                    .dep_outputs
                    .get(&(name.clone(), *slot))
                    .map(String::as_str);
                if previous_digest != Some(digest.as_str()) {
                    return Some(Reason::DepOutputChanged {
                        action: name.clone(),
                    });
                }
            }
        }
        if previous.declared_key != declared_key {
            return Some(Reason::ArgvChanged);
        }
        None
    }
}

impl std::fmt::Display for Reason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Reason::FirstBuild => f.write_str("first build: no recorded state"),
            Reason::InputChanged { token, old, new } => {
                write!(f, "input {token} changed: {old} -> {new}")
            }
            Reason::ArgvChanged => f.write_str("argv or key-affecting settings changed"),
            Reason::ToolchainChanged => f.write_str("toolchain fingerprint changed"),
            Reason::DepOutputChanged { action } => {
                write!(f, "dependency output changed: {action}")
            }
            Reason::ManifestMiss => {
                f.write_str("discovered-input manifests existed but none verified")
            }
            Reason::CacheMiss => f.write_str("cache miss"),
            Reason::Forced => f.write_str("forced onto this build"),
        }
    }
}

/// What one action's last settled build looked like (HM-15): the declared
/// key it cached under, the input digests its key was built from, the
/// fingerprints that gate them, the dependency output digests that re-keyed
/// it, and the digest of the output it produced. Everything is hex or
/// token text — nothing absolute, nothing wall-clock (A.6).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionRecord {
    /// The action id.
    pub action_id: String,
    /// The declared key text (`hbr:v1:<domain>:<hex>`).
    pub declared_key: String,
    /// The BLAKE3 hex digest of the output payload the action last settled
    /// with.
    pub output_digest: String,
    /// The toolchain fingerprint behind the declared key (empty for
    /// actions without a preimage).
    pub toolchain: String,
    /// The SDK fingerprint behind the declared key (empty for actions
    /// without a preimage).
    pub sdk: String,
    /// The declared input digests, token text to BLAKE3 hex.
    pub inputs: BTreeMap<String, String>,
    /// The dependency output digests the constructive trace folded in,
    /// keyed `(producer id, slot)` to BLAKE3 hex.
    pub dep_outputs: BTreeMap<(String, u32), String>,
    /// The observed duration of the action's last successful run,
    /// milliseconds (HM-41: the recorded cost history the scheduler's
    /// critical-path priority is built from; zero for never-run or
    /// cache-served actions whose history is unknown).
    pub cost_ms: u64,
}

impl ActionRecord {
    /// Builds the record of a two-level action from its HM-15 trace
    /// preimage (the declared preimage extended with the producers' output
    /// digests).
    #[must_use]
    pub fn from_trace(
        action_id: &ActionId,
        declared_key: &hbr_cas::ActionKey,
        trace: &hbr_cas::KeyPreimage,
        dep_outputs: &[hbr_cas::DepOutput],
    ) -> Self {
        ActionRecord {
            action_id: action_id.to_string(),
            declared_key: declared_key.to_string(),
            output_digest: String::new(),
            toolchain: trace.toolchain_fingerprint().to_owned(),
            sdk: trace.sdk_fingerprint().to_owned(),
            inputs: trace
                .inputs()
                .iter()
                .map(|(token, digest)| (token.to_string(), digest.to_hex()))
                .collect(),
            dep_outputs: dep_outputs
                .iter()
                .map(|output| ((output.action.clone(), output.slot), output.digest.to_hex()))
                .collect(),
            cost_ms: 0,
        }
    }

    /// Builds the record of a single-level action (no preimage): only the
    /// declared identity and the output digest are known.
    #[must_use]
    pub fn from_declared(action_id: &ActionId, declared_key: &hbr_cas::ActionKey) -> Self {
        ActionRecord {
            action_id: action_id.to_string(),
            declared_key: declared_key.to_string(),
            output_digest: String::new(),
            toolchain: String::new(),
            sdk: String::new(),
            inputs: BTreeMap::new(),
            dep_outputs: BTreeMap::new(),
            cost_ms: 0,
        }
    }

    /// Encodes one record into the frame payload (length-prefixed fields,
    /// little-endian counts — the HM-04 frame conventions).
    fn encode(&self, out: &mut Vec<u8>) {
        push_str(out, &self.action_id);
        push_str(out, &self.declared_key);
        push_str(out, &self.output_digest);
        push_str(out, &self.toolchain);
        push_str(out, &self.sdk);
        out.extend_from_slice(&self.cost_ms.to_le_bytes());
        out.extend_from_slice(
            &u32::try_from(self.inputs.len())
                .expect("input count fits u32")
                .to_le_bytes(),
        );
        for (token, digest) in &self.inputs {
            push_str(out, token);
            push_str(out, digest);
        }
        out.extend_from_slice(
            &u32::try_from(self.dep_outputs.len())
                .expect("dep output count fits u32")
                .to_le_bytes(),
        );
        for ((action, slot), digest) in &self.dep_outputs {
            push_str(out, action);
            out.extend_from_slice(&slot.to_le_bytes());
            push_str(out, digest);
        }
    }

    /// Decodes one record from the frame cursor; `None` on any bounds or
    /// shape violation (the caller discards the whole frame — A4).
    fn decode(cursor: &mut FrameCursor) -> Option<Self> {
        let action_id = cursor.str_()?;
        let declared_key = cursor.str_()?;
        let output_digest = cursor.str_()?;
        let toolchain = cursor.str_()?;
        let sdk = cursor.str_()?;
        let cost_ms = cursor.u64()?;
        let input_count = cursor.u32()?;
        let mut inputs = BTreeMap::new();
        for _ in 0..input_count {
            let token = cursor.str_()?;
            let digest = cursor.str_()?;
            inputs.insert(token, digest);
        }
        let dep_count = cursor.u32()?;
        let mut dep_outputs = BTreeMap::new();
        for _ in 0..dep_count {
            let action = cursor.str_()?;
            let slot = cursor.u32()?;
            let digest = cursor.str_()?;
            dep_outputs.insert((action, slot), digest);
        }
        Some(ActionRecord {
            action_id,
            declared_key,
            output_digest,
            toolchain,
            sdk,
            inputs,
            dep_outputs,
            cost_ms,
        })
    }
}

/// A byte cursor over the frame payload (the HM-04 decode conventions).
struct FrameCursor<'a> {
    raw: &'a [u8],
    pos: usize,
}

impl FrameCursor<'_> {
    fn u32(&mut self) -> Option<u32> {
        let slice = self.raw.get(self.pos..self.pos.checked_add(4)?)?;
        self.pos += 4;
        Some(u32::from_le_bytes(slice.try_into().expect("4 bytes")))
    }

    fn u64(&mut self) -> Option<u64> {
        let slice = self.raw.get(self.pos..self.pos.checked_add(8)?)?;
        self.pos += 8;
        Some(u64::from_le_bytes(slice.try_into().expect("8 bytes")))
    }

    fn bytes(&mut self, len: usize) -> Option<&[u8]> {
        let slice = self.raw.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(slice)
    }

    fn str_(&mut self) -> Option<String> {
        let len = self.u32()? as usize;
        let slice = self.bytes(len)?;
        String::from_utf8(slice.to_vec()).ok()
    }
}

fn push_str(out: &mut Vec<u8>, text: &str) {
    out.extend_from_slice(
        &u32::try_from(text.len())
            .expect("field length fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(text.as_bytes());
}

/// What one [`StateStore::load`] produced: the records (empty when the
/// state was discarded — A4) plus the diagnostics that explain the
/// degradation.
#[derive(Debug, Clone)]
pub struct StateLoad {
    /// The action records, empty after a discard.
    pub records: BTreeMap<ActionId, ActionRecord>,
    /// The diagnostics recorded during the load (corruption, version
    /// mismatch, io failures).
    pub diagnostics: Vec<Diagnostic>,
}

/// The per-repo action-record store (A.11: `.hobereau/state`): one
/// checksum-framed, versioned record set per repo at `<state-dir>/graph.v1`.
pub struct StateStore {
    path: PathBuf,
}

impl StateStore {
    /// Opens (and creates) the state directory. `state_dir` is the
    /// directory that receives `graph.v1` — the caller resolves it from the
    /// configuration (`.hobereau/state` under the repo root, A.11).
    ///
    /// # Errors
    ///
    /// [`GraphError::StateIo`] (`HBR-0212`) when the directory cannot be
    /// created.
    pub fn open(state_dir: &Path) -> Result<Self, GraphError> {
        std::fs::create_dir_all(state_dir).map_err(|error| GraphError::StateIo {
            detail: format!("cannot create {}: {error}", state_dir.display()),
        })?;
        Ok(StateStore {
            path: state_dir.join("graph.v1"),
        })
    }

    /// The file path the records persist to.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads the record set. A missing file is the normal first run: an
    /// empty record set, no diagnostics. Anything that cannot be trusted —
    /// bad magic, wrong schema version, checksum mismatch, a record out of
    /// bounds, trailing bytes — is discarded whole (A4: "Corrupt or
    /// schema-mismatched state is discarded with a diagnostic and rebuilt
    /// from CAS, never trusted") and reported as `HBR-0211`.
    /// # Panics
    ///
    /// Panics only on a cursor read that the frame-length check above
    /// makes unreachable (the magic, version and count fields are all
    /// inside `min_len`).
    #[must_use]
    pub fn load(&self) -> StateLoad {
        let raw = match std::fs::read(&self.path) {
            Ok(raw) => raw,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return StateLoad {
                    records: BTreeMap::new(),
                    diagnostics: Vec::new(),
                };
            }
            Err(error) => {
                return StateLoad {
                    records: BTreeMap::new(),
                    diagnostics: vec![
                        GraphError::StateIo {
                            detail: format!("cannot read {}: {error}", self.path.display()),
                        }
                        .diagnostic(),
                    ],
                };
            }
        };
        let corrupt = |detail: String| StateLoad {
            records: BTreeMap::new(),
            diagnostics: vec![GraphError::StateInvalid { detail }.diagnostic()],
        };
        let min_len = MAGIC.len() + 4 + 8 + 32;
        if raw.len() < min_len {
            return corrupt("shorter than an empty frame".to_owned());
        }
        if &raw[..MAGIC.len()] != MAGIC {
            return corrupt("bad magic".to_owned());
        }
        let mut cursor = FrameCursor {
            raw: &raw,
            pos: MAGIC.len(),
        };
        let version = cursor.u32().expect("bounds checked above");
        if version != FORMAT_VERSION {
            return StateLoad {
                records: BTreeMap::new(),
                diagnostics: vec![
                    GraphError::StateInvalid {
                        detail: format!("schema version {version} is not {FORMAT_VERSION}"),
                    }
                    .diagnostic(),
                ],
            };
        }
        let count = cursor.u64().expect("bounds checked above");
        let payload_end = raw.len() - 32;
        let checksum = blake3_hash(&raw[..payload_end]);
        if checksum.as_bytes() != &raw[payload_end..] {
            return corrupt("checksum mismatch".to_owned());
        }
        let mut records = BTreeMap::new();
        for _ in 0..count {
            let Some(record) = ActionRecord::decode(&mut cursor) else {
                return corrupt("record out of bounds".to_owned());
            };
            let Ok(id) = ActionId::new(record.action_id.clone()) else {
                return corrupt("record carries an empty action id".to_owned());
            };
            records.insert(id, record);
        }
        if cursor.pos != payload_end {
            return corrupt("trailing bytes after the last record".to_owned());
        }
        StateLoad {
            records,
            diagnostics: Vec::new(),
        }
    }

    /// Persists one record set atomically. The caller passes exactly the
    /// records of the graph it ran — records of actions the graph no longer
    /// contains are dropped here (the HM-15 state GC), so the file never
    /// grows past the live graph.
    ///
    /// # Errors
    ///
    /// [`GraphError::StateIo`] (`HBR-0212`) when the write fails. The
    /// scheduler reports it as an observational note: stale state only
    /// costs reasons, never correctness.
    /// # Panics
    ///
    /// Panics only if a payload length exceeds `u64::MAX` — impossible for
    /// any record set that fits in addressable memory; lengths come from
    /// `Vec::len`.
    pub fn save(&self, records: &BTreeMap<ActionId, ActionRecord>) -> Result<(), GraphError> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
        out.extend_from_slice(
            &u64::try_from(records.len())
                .expect("record count fits u64")
                .to_le_bytes(),
        );
        for record in records.values() {
            record.encode(&mut out);
        }
        let checksum = blake3_hash(&out);
        out.extend_from_slice(checksum.as_bytes());
        hbr_fs::write_atomic(&self.path, &out).map_err(|error| GraphError::StateIo {
            detail: format!("cannot write {}: {error}", self.path.display()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_cas::{ArgToken, Domain, KeyBuilder};
    use hbr_fs::{Digest, PathToken};

    fn state_dir(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-graph-state-{label}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    fn sample_record(id: &str) -> ActionRecord {
        ActionRecord {
            action_id: id.to_owned(),
            declared_key: format!("hbr:v1:clang:{id}"),
            output_digest: Digest::of_bytes(id.as_bytes()).to_hex(),
            toolchain: "toolchain-fp".to_owned(),
            sdk: "sdk-fp".to_owned(),
            inputs: BTreeMap::from([(
                "@repo/src/a.c".to_owned(),
                Digest::of_bytes(b"a.c").to_hex(),
            )]),
            dep_outputs: BTreeMap::from([(("lib".to_owned(), 0), Digest::of_bytes(b"o").to_hex())]),
            cost_ms: 12,
        }
    }

    /// HM-15 scope (slice b): a save/load round trip restores every record
    /// field exactly.
    #[test]
    fn save_and_load_round_trip_every_field() {
        let store = StateStore::open(&state_dir("round-trip")).expect("opens");
        let mut records = BTreeMap::new();
        records.insert(ActionId::new("a").expect("id"), sample_record("a"));
        records.insert(ActionId::new("b").expect("id"), sample_record("b"));
        store.save(&records).expect("saves");
        let loaded = store.load();
        assert!(loaded.diagnostics.is_empty(), "{:?}", loaded.diagnostics);
        assert_eq!(loaded.records.len(), 2);
        assert_eq!(
            loaded.records[&ActionId::new("b").expect("id")],
            sample_record("b")
        );
        assert_eq!(
            loaded.records[&ActionId::new("a").expect("id")].cost_ms,
            12,
            "HM-41: the recorded cost round-trips"
        );
    }

    /// HM-15 A4 mechanics: a corrupted frame (and a wrong schema version)
    /// is discarded with a diagnostic, never trusted, never an error.
    #[test]
    fn corrupt_and_version_mismatched_state_is_discarded_with_a_diagnostic() {
        let store = StateStore::open(&state_dir("corrupt")).expect("opens");
        std::fs::write(&store.path, b"garbage that is not a frame at all").expect("writes");
        let loaded = store.load();
        assert_eq!(loaded.records.len(), 0, "A4: never trusted");
        assert_eq!(
            loaded.diagnostics[0].code().to_string(),
            "HBR-0211",
            "the discard carries the state diagnostic"
        );

        let mut frame = Vec::new();
        frame.extend_from_slice(MAGIC);
        frame.extend_from_slice(&999u32.to_le_bytes());
        store
            .save(&BTreeMap::new())
            .expect("a valid empty frame saves");
        let raw = std::fs::read(&store.path).expect("readable");
        frame.extend_from_slice(&raw[MAGIC.len() + 4..]);
        std::fs::write(&store.path, &frame).expect("writes");
        let loaded = store.load();
        assert_eq!(loaded.records.len(), 0);
        assert_eq!(loaded.diagnostics[0].code().to_string(), "HBR-0211");
    }

    /// A missing state file is the normal first build: empty records, no
    /// diagnostics.
    #[test]
    fn missing_state_is_an_empty_first_build() {
        let store = StateStore::open(&state_dir("first-build")).expect("opens");
        let loaded = store.load();
        assert_eq!(loaded.records.len(), 0);
        assert_eq!(loaded.diagnostics.len(), 0);
    }

    /// HM-15 scope (slice c, GC): saving a record set drops the records of
    /// actions the graph no longer contains.
    #[test]
    fn save_gc_drops_records_of_removed_actions() {
        let store = StateStore::open(&state_dir("gc")).expect("opens");
        let mut records = BTreeMap::new();
        records.insert(ActionId::new("a").expect("id"), sample_record("a"));
        records.insert(ActionId::new("gone").expect("id"), sample_record("gone"));
        store.save(&records).expect("saves");
        let mut kept = BTreeMap::new();
        kept.insert(ActionId::new("a").expect("id"), sample_record("a"));
        store.save(&kept).expect("saves the pruned set");
        let loaded = store.load();
        assert_eq!(
            loaded.records.len(),
            1,
            "the removed action's record is GC'd"
        );
        assert!(
            loaded
                .records
                .contains_key(&ActionId::new("a").expect("id"))
        );
    }

    /// HM-15 A3 mechanics: the reason derivation names the token and both
    /// digests for an input change, the producer for a dep-output change,
    /// and precedence is deterministic.
    #[test]
    fn derive_names_tokens_producers_and_precedence() {
        let trace = KeyBuilder::new(Domain::Clang)
            .toolchain_fingerprint("tc")
            .sdk_fingerprint("sdk")
            .arg(ArgToken::lit("clang"))
            .input(
                PathToken::new("src/a.c").expect("token"),
                Digest::of_bytes(b"v2"),
            )
            .build();
        let dep_outputs = vec![("lib".to_owned(), 0u32, Digest::of_bytes(b"o2").to_hex())];

        // No previous record: FirstBuild.
        assert_eq!(
            Reason::derive(None, "hbr:v1:clang:x", Some(&trace), &dep_outputs),
            Some(Reason::FirstBuild)
        );

        // Toolchain beats inputs.
        let mut previous = ActionRecord {
            action_id: "a".to_owned(),
            declared_key: "hbr:v1:clang:x".to_owned(),
            output_digest: String::new(),
            toolchain: "tc-old".to_owned(),
            sdk: "sdk".to_owned(),
            inputs: BTreeMap::from([(
                "@repo/src/a.c".to_owned(),
                Digest::of_bytes(b"v1").to_hex(),
            )]),
            dep_outputs: BTreeMap::from([(
                ("lib".to_owned(), 0u32),
                Digest::of_bytes(b"o1").to_hex(),
            )]),
            cost_ms: 0,
        };
        assert_eq!(
            Reason::derive(
                Some(&previous),
                "hbr:v1:clang:x",
                Some(&trace),
                &dep_outputs
            ),
            Some(Reason::ToolchainChanged)
        );

        // The input change names the token and both digests.
        previous.toolchain = "tc".to_owned();
        let reason = Reason::derive(
            Some(&previous),
            "hbr:v1:clang:x",
            Some(&trace),
            &dep_outputs,
        )
        .expect("an input changed");
        let Reason::InputChanged { token, old, new } = reason else {
            panic!("expected InputChanged, got {reason}");
        };
        assert_eq!(token, "@repo/src/a.c");
        assert_eq!(old, Digest::of_bytes(b"v1").to_hex());
        assert_eq!(new, Digest::of_bytes(b"v2").to_hex());

        // The dep-output change names the producer (inputs equal).
        previous
            .inputs
            .insert("@repo/src/a.c".to_owned(), Digest::of_bytes(b"v2").to_hex());
        let reason = Reason::derive(
            Some(&previous),
            "hbr:v1:clang:x",
            Some(&trace),
            &dep_outputs,
        )
        .expect("a dep output changed");
        assert_eq!(
            reason,
            Reason::DepOutputChanged {
                action: "lib".to_owned()
            }
        );

        // Everything equal but the declared key: ArgvChanged.
        previous.dep_outputs =
            BTreeMap::from([(("lib".to_owned(), 0u32), Digest::of_bytes(b"o2").to_hex())]);
        assert_eq!(
            Reason::derive(
                Some(&previous),
                "hbr:v1:clang:y",
                Some(&trace),
                &dep_outputs
            ),
            Some(Reason::ArgvChanged)
        );

        // Everything equal: no state reason (the caller reports the cache
        // outcome).
        assert_eq!(
            Reason::derive(
                Some(&previous),
                "hbr:v1:clang:x",
                Some(&trace),
                &dep_outputs
            ),
            None
        );
    }
}
