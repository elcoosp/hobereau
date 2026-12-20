//! The HM-119 model-based test for the CAS store (milestones/HM-119.md
//! scope: "model-based tests (CAS, StatCache)"): a seeded operation
//! sequence drives the real store — puts, gets, clone-outs, injected
//! corruptions and refused writes — against a model that tracks the
//! bytes each key *should* hold. After every operation the served bytes
//! must equal the model's or be a miss: a corrupt or partial output is
//! never handed out (the A2 invariant, exercised over thousands of
//! deterministic steps rather than hand-picked ones).

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hbr_cas::sim::{CasFault, ChaosFaultHook, Corruption, WriteFaultHook, blob_path};
use hbr_cas::{ActionKey, ArgToken, CasStore, Domain, Get, KeyBuilder};

/// The replay seed of the operation sequence (logged, like the chaos
/// seeds; rerun with a different seed for a different trace).
const SEED: u64 = 0x1199_00C0;

/// The seeded PRNG (xorshift64\*, the same shape the graph sim uses —
/// this test is self-contained in `hbr-cas`, which does not depend on
/// `hbr-graph`).
fn next_random(state: &mut u64) -> u64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    x.wrapping_mul(0x2545_F491_4F6C_DD1D)
}

fn scratch(label: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("hbr-cas-hm119-model-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A deterministic action key (token-shaped argv only).
fn key_for(id: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Module)
        .toolchain_fingerprint("hm119-model-toolchain")
        .sdk_fingerprint("hm119-model-sdk")
        .arg(ArgToken::lit("model"))
        .arg(ArgToken::lit(format!("@repo/{id}")))
        .build();
    ActionKey::of(&preimage)
}

/// The payload of `(key, version)`: deterministic, versioned bytes long
/// enough for a partial write to matter.
fn payload_for(id: &str, version: u64) -> Vec<u8> {
    let mut bytes = format!("{id}:v{version}:").into_bytes();
    let base = u32::try_from(version % 251).unwrap_or(0);
    bytes.extend(
        (0..96u32).map(|i| u8::try_from((i * 7 + base) % 251).expect("in range")),
    );
    bytes
}

/// The model: the live version per key, and the keys whose *stored
/// bytes* are known-torn and not yet consumed by a consult (the consult
/// quarantines them; a re-put after the consult restores them).
#[derive(Default)]
struct Model {
    live: BTreeMap<String, u64>,
    torn_on_disk: BTreeSet<String>,
}

impl Model {
    /// The bytes the store must serve for `id`: the live payload when
    /// the entry is intact, nothing when it is torn or absent.
    fn expected(&self, id: &str) -> Option<Vec<u8>> {
        if self.torn_on_disk.contains(id) {
            return None;
        }
        self.live.get(id).map(|version| payload_for(id, *version))
    }

    /// Whether the store still holds an entry for `id` at all (an intact
    /// entry, or a torn one not yet consumed).
    fn holds(&self, id: &str) -> bool {
        self.live.contains_key(id) || self.torn_on_disk.contains(id)
    }
}

/// The HM-119 A2 scope (model-based CAS test): over a seeded sequence of
/// 2000 operations the store never serves bytes other than the model's —
/// corruption is quarantined on the next consult, refused writes store
/// nothing, and every re-put restores service.
///
/// > **A2** "Injected faults never produce a corrupt or partial output
/// > that is later served from cache."
#[test]
fn hm119_model_cas_never_serves_wrong_bytes() {
    let dir = scratch("cas");
    let hook = Arc::new(ChaosFaultHook::new());
    let store = CasStore::open(&dir)
        .expect("store opens")
        .with_fault_hook(Arc::clone(&hook) as Arc<dyn WriteFaultHook>);
    let keys: Vec<(String, ActionKey)> = ["k0", "k1", "k2", "k3", "k4", "k5"]
        .iter()
        .map(|id| ((*id).to_owned(), key_for(id)))
        .collect();
    let mut model = Model::default();
    let mut state = SEED;
    let mut steps_with_fault = 0usize;

    for step in 0..2000u64 {
        let roll = next_random(&mut state) % 8;
        let index = usize::try_from(next_random(&mut state) % 6).expect("bounded");
        let (id, key) = &keys[index];
        match roll {
            // A put: the store is content-addressed — one key holds one
            // payload forever. A key the store already holds is re-put
            // with its own bytes (the idempotent path); a fresh key gets
            // a fresh payload. A torn entry is consulted first (the
            // consult quarantines it — the production recovery order),
            // then the put restores the entry.
            0 | 1 | 2 => {
                hook.disarm_all();
                if model.torn_on_disk.contains(id) {
                    let served = store.get(key).expect("the read is infallible");
                    assert_eq!(
                        served,
                        Get::Miss,
                        "the torn entry is never served"
                    );
                    assert!(!store.contains(key), "the consult quarantined it");
                    model.torn_on_disk.remove(id);
                    model.live.remove(id);
                }
                let version = model.live.get(id).map_or(step, |v| *v);
                let payload = payload_for(id, version);
                store
                    .put(key, &payload, 5)
                    .unwrap_or_else(|error| {
                        panic!("step {step}: put for {id} failed: {error:?}")
                    });
                model.live.insert(id.clone(), version);
            }
            // A get: the served bytes must be the model's or a miss.
            3 | 4 => {
                let served = store.get(key).expect("the read is infallible");
                match (&model.expected(id), served) {
                    (Some(expected), Get::Hit(bytes)) => {
                        assert_eq!(
                            bytes, *expected,
                            "step {step}: the store served different bytes for {id}"
                        );
                    }
                    (None, Get::Miss) => {}
                    (None, Get::Hit(_)) => {
                        panic!("step {step}: the store served an entry the model holds no intact bytes for ({id})");
                    }
                    (Some(_), Get::Miss) => {
                        panic!("step {step}: the store lost an intact entry ({id})");
                    }
                }
                if model.torn_on_disk.contains(id) {
                    // The consult consumed the torn entry: it is gone
                    // until a re-put.
                    model.torn_on_disk.remove(id);
                    model.live.remove(id);
                }
            }
            // A clone-out: the same contract on the materialize path.
            5 => {
                let dst = dir.join(format!("clone-out-{step}"));
                match store.clone_out(key, &dst, &hbr_fs::FileCopy::new()) {
                    Ok(_) => {
                        let bytes = std::fs::read(&dst).expect("the copy exists");
                        assert_eq!(
                            Some(bytes),
                            model.expected(id),
                            "step {step}: clone-out served different bytes for {id}"
                        );
                        assert!(
                            !model.torn_on_disk.contains(id),
                            "step {step}: clone-out served a torn entry ({id})"
                        );
                    }
                    Err(_) => {
                        // The only legal refusals: nothing is held, or a
                        // torn entry the consult just quarantined (gone
                        // until a re-put).
                        if model.torn_on_disk.contains(id) {
                            model.torn_on_disk.remove(id);
                            model.live.remove(id);
                        } else {
                            assert!(
                                !model.holds(id),
                                "step {step}: clone-out refused an intact entry ({id})"
                            );
                        }
                    }
                }
            }
            // An injected corruption of stored bytes: the model marks
            // the entry torn — the next consult must miss.
            6 => {
                let blob = blob_path(&store, key);
                if blob.is_file() {
                    let keep = usize::try_from(next_random(&mut state) % 32 + 1)
                        .expect("bounded");
                    Corruption::Truncate { keep }
                        .apply(&blob)
                        .expect("the corruption applies");
                    model.torn_on_disk.insert(id.clone());
                }
            }
            // A disk-full fault on the first store of a fresh key: the
            // write is refused, the model is unchanged, nothing new is
            // served. (A held key re-puts idempotently — the consult
            // happens before any write — so the fault is only armed for
            // a key the store does not hold.)
            _ => {
                if !model.holds(id) {
                    hook.disarm_all();
                    hook.arm(hook.next_ordinal(), CasFault::DiskFull);
                    let payload = payload_for(id, step);
                    let refused = store.put(key, &payload, 5).is_err();
                    hook.fired_and_clear("the armed disk-full fired");
                    steps_with_fault += 1;
                    assert!(refused, "step {step}: the disk-full put is refused");
                } else if model.torn_on_disk.contains(id) {
                    let served = store.get(key).expect("the read is infallible");
                    assert_eq!(served, Get::Miss, "the torn entry is never served");
                    model.torn_on_disk.remove(id);
                    model.live.remove(id);
                } else {
                    let served = store.get(key).expect("the read is infallible");
                    assert_eq!(
                        served,
                        Get::Hit(model.expected(id).expect("the held entry is intact")),
                        "step {step}: the held entry serves its bytes"
                    );
                }
            }
        }
    }

    // The final sweep agrees with the model: exactly the intact entries
    // verify, exactly the torn ones still on disk are quarantined.
    let report = store
        .verify_keys(keys.iter().map(|(_, key)| key).collect::<Vec<_>>())
        .expect("the sweep succeeds");
    let intact = keys
        .iter()
        .map(|(id, _)| id.as_str())
        .filter(|id| model.expected(id).is_some())
        .count();
    let torn = keys
        .iter()
        .map(|(id, _)| id.as_str())
        .filter(|id| model.torn_on_disk.contains(*id))
        .count();
    assert_eq!(
        report.verified, intact,
        "the sweep verifies exactly the model's intact entries"
    );
    assert_eq!(
        report.quarantined.len(),
        torn,
        "the sweep quarantines exactly the model's torn entries still on disk"
    );
    assert!(steps_with_fault > 0, "the disk-full branch fired");
    let _ = std::fs::remove_dir_all(&dir);
}
