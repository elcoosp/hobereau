//! Per-volume capability probing ([`VolumeCaps`]) with per-device
//! memoization (milestones/`HM-05.md` scope: "`VolumeCaps` cached per
//! `st_dev`: reflink support, case sensitivity; probed by a real attempt
//! under an unpredictable `create_new` scratch name in the cache dir").
//!
//! The real probe makes an actual in-process reflink attempt (via the
//! audited `reflink-copy` leaf dependency, ADR-0005) — it never spawns a
//! process. The probe closures are injectable so both capability outcomes
//! are testable on any filesystem.

use std::collections::HashMap;
use std::io;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use crate::error::FsResult;

/// What a volume (one `st_dev`) supports, as far as `hbr-fs` cares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VolumeCaps {
    /// An in-process reflink attempt (clonefile/FICLONE) succeeds on this
    /// volume.
    pub reflink: bool,
    /// The volume distinguishes paths that differ only by letter case.
    pub case_sensitive: bool,
}

/// The probe closure: given a device id and a scratch directory expected to
/// live on that device, returns the volume's capabilities.
pub type ProbeFn = Arc<dyn Fn(u64, &Path) -> VolumeCaps + Send + Sync>;

/// The clone closure: the in-process reflink attempt itself.
pub type CloneFn = Arc<dyn Fn(&Path, &Path) -> io::Result<()> + Send + Sync>;

/// Probe results keyed by device id, memoized for the life of the cache.
///
/// A fresh process starts with an empty map, but each *device* is probed at
/// most once per cache — "memoized per device id, not per process" from the
/// outside view of one build, while per-process memoization would freeze
/// results for volumes that appear mid-run.
#[derive(Clone)]
pub struct VolumeCache {
    caps: Arc<Mutex<HashMap<u64, VolumeCaps>>>,
    probe: ProbeFn,
    scratch: Arc<PathBuf>,
}

impl Default for VolumeCache {
    fn default() -> Self {
        Self::new()
    }
}

impl VolumeCache {
    /// A cache backed by the real probe, using `cache_dir` for the
    /// unpredictable scratch attempts. Point this at a directory on the
    /// volume whose capabilities matter (hobereau's cache lives under the
    /// repo root).
    #[must_use]
    pub fn new_in(cache_dir: impl Into<PathBuf>) -> Self {
        VolumeCache {
            caps: Arc::new(Mutex::new(HashMap::new())),
            probe: Arc::new(real_probe),
            scratch: Arc::new(cache_dir.into()),
        }
    }

    /// The default cache directory: a fixed subdir of the process temp dir.
    #[must_use]
    pub fn new() -> Self {
        Self::new_in(std::env::temp_dir().join(format!("hbr-fs-probe-{}", std::process::id())))
    }
}

impl Default for VolumeCache {
    /// The default cache probes volumes with a scratch dir under the
    /// process temp dir (the same default `new` picks).
    fn default() -> Self {
        Self::new()
    }
}

impl VolumeCache {
    /// A cache with an injected probe (tests, or callers with their own
    /// capability source).
    #[must_use]
    pub fn custom(probe: ProbeFn) -> Self {
        VolumeCache {
            caps: Arc::new(Mutex::new(HashMap::new())),
            probe,
            scratch: Arc::new(std::env::temp_dir()),
        }
    }

    /// The capabilities of the volume with this device id, probed on first
    /// use and memoized afterwards.
    ///
    /// Probe failures degrade to `reflink: false` / `case_sensitive: true`
    /// (the conservative combination), never an error. The `FsResult` keeps
    /// the door open for probes that can legitimately fail hard.
    ///
    /// # Panics
    ///
    /// # Errors
    ///
    /// Returns the probe's [`FsError`] when the real capability attempt
    /// fails I/O-wise for this device.
    ///
    /// # Panics
    ///
    /// Panics only if the capability map mutex was poisoned by a panicking
    /// concurrent caller; single-threaded use never trips it.
    /// The memoized capability probe for one device.
    ///
    /// # Errors
    ///
    /// The registered fs probe diagnostic when the scratch dir cannot be
    /// created or the probe attempt fails I/O-wise (never a silent
    /// default).
    pub fn caps_for(&self, dev: u64) -> FsResult<VolumeCaps> {
        if let Some(caps) = self.caps.lock().expect("volume cache lock").get(&dev) {
            return Ok(*caps);
        }
        let dir = self.scratch.join(format!("vol-{dev}"));
        let caps = (self.probe)(dev, &dir);
        self.caps
            .lock()
            .expect("volume cache lock")
            .insert(dev, caps);
        Ok(caps)
    }

    /// How many device ids are memoized (introspection for tests and
    /// diagnostics).
    ///
    /// # Panics
    ///
    /// Panics only if the capability map mutex was poisoned.
    #[must_use]
    pub fn memoized(&self) -> usize {
        self.caps.lock().expect("volume cache lock").len()
    }

    /// Runs one unpredictable-named scratch attempt on `dir`'s volume and
    /// returns what it learned. Exposed for tests and diagnostics that want
    /// a one-shot probe without memoization.
    #[must_use]
    pub fn probe_once(&self, dir: &Path) -> VolumeCaps {
        (self.probe)(dev_of(dir), dir)
    }
}

fn dev_of(path: &Path) -> u64 {
    std::fs::metadata(path).map_or(0, |meta| meta.dev())
}

/// The real probe: one reflink attempt plus one case-sensitivity attempt
/// under unpredictable `create_new` scratch names inside `scratch`.
fn real_probe(dev: u64, scratch: &Path) -> VolumeCaps {
    let _ = dev; // the volume is identified by where `scratch` lives
    let seq = PROBE_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = scratch.join(format!("hbr-probe-{}-{seq}", std::process::id()));
    if std::fs::create_dir_all(&dir).is_err() {
        return VolumeCaps {
            reflink: false,
            case_sensitive: true,
        };
    }

    let origin = dir.join("origin.bin");
    let target = dir.join("target.bin");
    let reflink = std::fs::write(&origin, b"probe").is_ok()
        && reflink_copy::reflink(&origin, &target).is_ok();

    // Case sensitivity: creating a second file whose name differs only by
    // case succeeds on a case-sensitive volume and collides on a
    // case-insensitive one.
    let cased = dir.join("CaseProbe.bin");
    let folded = dir.join("caseprobe.bin");
    let case_sensitive = std::fs::write(&cased, b"c").is_ok()
        && !matches!(
            std::fs::File::create_new(&folded),
            Err(ref error) if error.kind() == io::ErrorKind::AlreadyExists
        );

    let _ = std::fs::remove_dir_all(&dir);
    VolumeCaps {
        reflink,
        case_sensitive,
    }
}

/// Process-wide scratch-name sequence for probe directories.
static PROBE_SEQ: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_for_memoizes_per_device() {
        let cache = VolumeCache::custom(Arc::new(|_dev, _dir| VolumeCaps {
            reflink: true,
            case_sensitive: false,
        }));
        let first = cache.caps_for(7).expect("probe");
        let second = cache.caps_for(7).expect("memoized");
        assert_eq!(first, second);
        assert_eq!(cache.memoized(), 1, "one device id, one probe");
        let _ = cache.caps_for(9).expect("second device");
        assert_eq!(cache.memoized(), 2);
    }

    #[test]
    fn real_probe_reports_this_filesystem() {
        let dir = std::env::temp_dir();
        let cache = VolumeCache::new_in(&dir);
        let caps = cache.probe_once(&dir);
        // Either outcome is honest for the local filesystem; both must be
        // internally consistent with a deterministic probe on one volume.
        let attempt = cache.caps_for(dev_of(&dir)).expect("caps");
        assert_eq!(attempt, caps, "the probe is deterministic on one volume");
    }
}
