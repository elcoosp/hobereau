//! The HM-119 fault-injection seam for the store (milestones/HM-119.md
//! scope: "Clock, Fs and Spawner seams; seeded executor with fault
//! injection"): the hooks that turn *real writes* into the faults the
//! chaos executor schedules — a truncated byte stream (the torn
//! temp+rename a crash leaves behind), a failed write (disk full) — plus
//! the corruption helpers that mutate *already-stored* bytes through the
//! real on-disk layout (the crash-after-rename window).
//!
//! Everything here is a seam, not a simulation: the faults land through
//! the same `write_atomic` path and the same layout the production build
//! uses, and the defense they are measured against is the real
//! verify-on-read (the meta sidecar's recorded payload digest, checked on
//! every consult). The hook is `None` in every production binary — one
//! branch per put, static dispatch where it matters (the milestone's
//! "static dispatch in release" mitigation).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::key::ActionKey;
use crate::store::CasStore;

/// The write-path fault seam ([`CasStore::with_fault_hook`]): consulted
/// once per blob write, before the bytes reach the filesystem. The
/// default implementation injects nothing; the chaos hook
/// ([`ChaosFaultHook`]) implements the scheduled faults.
pub trait WriteFaultHook: Send + Sync {
    /// Resolves one blob write: `Ok(bytes)` proceeds (possibly truncated
    /// — a partial write), `Err(error)` fails it (disk full).
    ///
    /// # Errors
    ///
    /// The fault itself: implementations return the injected I/O error
    /// (disk full) here.
    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let _ = path;
        Ok(bytes.to_vec())
    }
}

/// One scheduled store fault.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CasFault {
    /// The write lands truncated to `keep` bytes: the torn state a crash
    /// mid-rename leaves behind. The meta sidecar still records the
    /// digest of the *full* payload, so verify-on-read refuses the entry.
    PartialWrite {
        /// How many bytes of the payload survive.
        keep: usize,
    },
    /// The write fails outright: the disk is full.
    DiskFull,
}

/// The chaos hook: a deterministic schedule of [`CasFault`]s keyed by the
/// global blob-write ordinal (1-based, counting every blob write the
/// store attempts while the hook is installed). Tests and the chaos
/// executor arm faults at chosen ordinals and read back what fired.
#[derive(Debug, Default)]
pub struct ChaosFaultHook {
    counter: AtomicUsize,
    armed: Mutex<std::collections::BTreeMap<usize, CasFault>>,
    fired: Mutex<Vec<(usize, CasFault)>>,
}

impl ChaosFaultHook {
    /// An empty hook: no fault armed, every write passes unchanged.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The ordinal the NEXT blob write consults (1-based): the arming
    /// primitive for "the very next write" schedules.
    #[must_use]
    pub fn next_ordinal(&self) -> usize {
        self.counter.load(Ordering::SeqCst) + 1
    }

    /// Arms `fault` on the `at_write`-th blob write (1-based, absolute
    /// over the hook's lifetime; see [`ChaosFaultHook::next_ordinal`]
    /// for the next-write primitive).
    ///
    /// # Panics
    ///
    /// Only when the armed-schedule mutex is poisoned, which cannot
    /// happen in practice: no fault path panics while the lock is held.
    pub fn arm(&self, at_write: usize, fault: CasFault) {
        self.armed
            .lock()
            .expect("the armed schedule never poisons (no fault panics while held)")
            .insert(at_write, fault);
    }

    /// Clears every armed fault (the recovery half of a chaos step).
    ///
    /// # Panics
    ///
    /// Only when the armed-schedule mutex is poisoned, which cannot
    /// happen in practice: no fault path panics while the lock is held.
    pub fn disarm_all(&self) {
        self.armed
            .lock()
            .expect("the armed schedule never poisons (no fault panics while held)")
            .clear();
    }

    /// The faults that fired so far, in ordinal order, as `(ordinal,
    /// fault)` pairs.
    ///
    /// # Panics
    ///
    /// Only when the fired-log mutex is poisoned, which cannot happen in
    /// practice: no fault path panics while the lock is held.
    #[must_use]
    pub fn fired(&self) -> Vec<(usize, CasFault)> {
        self.fired
            .lock()
            .expect("the fired log never poisons (no fault panics while held)")
            .clone()
    }

    /// Asserts the fired log is non-empty (with `expectation` as the
    /// failure text), then clears it — the test-side discipline: every
    /// armed fault is either asserted on or explicitly cleared, never
    /// left stale for a later assertion to trip over.
    ///
    /// # Panics
    ///
    /// Panics when no fault fired since the last clear.
    pub fn fired_and_clear(&self, expectation: &str) -> Vec<(usize, CasFault)> {
        let fired = self.fired();
        assert!(
            !fired.is_empty(),
            "{expectation}: no fault fired (log was empty)"
        );
        self.fired
            .lock()
            .expect("the fired log never poisons (no fault panics while held)")
            .clear();
        fired
    }
}

impl WriteFaultHook for ChaosFaultHook {
    fn write(&self, _path: &Path, bytes: &[u8]) -> io::Result<Vec<u8>> {
        let ordinal = self.counter.fetch_add(1, Ordering::SeqCst) + 1;
        let armed = self
            .armed
            .lock()
            .expect("the armed schedule never poisons (no fault panics while held)")
            .remove(&ordinal);
        let Some(fault) = armed else {
            return Ok(bytes.to_vec());
        };
        self.fired
            .lock()
            .expect("the fired log never poisons (no fault panics while held)")
            .push((ordinal, fault));
        match fault {
            CasFault::PartialWrite { keep } => {
                let keep = keep.min(bytes.len());
                Ok(bytes[..keep].to_vec())
            }
            CasFault::DiskFull => Err(io::Error::new(
                io::ErrorKind::StorageFull,
                "chaos fault: simulated disk full",
            )),
        }
    }
}

/// The kind of stored-state corruption the chaos helpers inject (the
/// crash-after-rename window: bytes mutate after a successful put).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corruption {
    /// Truncates the stored blob to `keep` bytes.
    Truncate {
        /// How many bytes survive.
        keep: usize,
    },
    /// Flips every bit of the byte at `offset`.
    FlipByte {
        /// The byte offset to flip.
        offset: usize,
    },
}

impl Corruption {
    /// Applies the corruption to the file at `path` (the real stored
    /// bytes, never a shadow copy).
    ///
    /// # Errors
    ///
    /// Propagates the filesystem error when the file cannot be read or
    /// rewritten (the caller's fault schedule is then incomplete and
    /// must fail the test).
    pub fn apply(self, path: &Path) -> io::Result<()> {
        let bytes = std::fs::read(path)?;
        let corrupted: Vec<u8> = match self {
            Corruption::Truncate { keep } => bytes[..keep.min(bytes.len())].to_vec(),
            Corruption::FlipByte { offset } => {
                let mut flipped = bytes;
                let at = offset.min(flipped.len().saturating_sub(1));
                flipped[at] = !flipped[at];
                flipped
            }
        };
        std::fs::write(path, &corrupted)
    }
}

/// The real blob path of `key` under `store` (the layout the corruption
/// helpers mutate: `<root>/<hash[0..2]>/<hash>`).
#[must_use]
pub fn blob_path(store: &CasStore, key: &ActionKey) -> PathBuf {
    store
        .root()
        .join(&key.digest_hex()[0..2])
        .join(key.digest_hex())
}

/// The real meta sidecar path of `key` under `store`
/// (`<root>/<hash[0..2]>/<hash>.meta`).
#[must_use]
pub fn meta_path(store: &CasStore, key: &ActionKey) -> PathBuf {
    store
        .root()
        .join(&key.digest_hex()[0..2])
        .join(format!("{}.meta", key.digest_hex()))
}
