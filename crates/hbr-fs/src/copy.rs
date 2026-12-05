//! Reflink-preferred file copy: `/bin/cp -c` when the probe succeeds,
//! `std::fs::copy` otherwise (docs/ARCHITECTURE.md §4, §5.2).
//!
//! `hbr-fs` is the one crate allowed to call `std::process::Command`
//! directly for the `cp -c` helper (§5.4); every other tool invocation in
//! the workspace goes through the `ToolDriver` seam.

use std::io;
use std::path::Path;
use std::process::Command;
use std::sync::OnceLock;

use crate::error::{FsError, FsResult};

/// Which mechanism a successful copy used.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CopyMechanism {
    /// The file was cloned via `/bin/cp -c` (APFS clonefile on macOS).
    Reflink,
    /// The file was copied with `std::fs::copy`.
    Fallback,
}

/// The probe closure: returns `true` when `cp -c` (clonefile) works on this
/// volume.
pub type ProbeFn = Box<dyn Fn() -> bool + Send + Sync>;

/// The executor closure for the reflink attempt.
pub type RunnerFn = Box<dyn Fn(&Path, &Path) -> io::Result<()> + Send + Sync>;

/// Copies files, preferring reflinks. The probe and runner are injectable
/// so both copy paths are testable with a faked probe (§12 HM-02 A3).
pub struct FileCopy {
    probe: ProbeFn,
    runner: RunnerFn,
}

impl FileCopy {
    /// The real backend: a one-shot `cp -c` probe on this volume and a
    /// `/bin/cp -c` executor.
    #[must_use]
    pub fn new() -> Self {
        FileCopy {
            probe: Box::new(real_probe),
            runner: Box::new(real_runner),
        }
    }

    /// A custom backend with injected probe/runner closures (tests, or
    /// callers that wrap `cp` themselves).
    #[must_use]
    pub fn custom(probe: ProbeFn, runner: RunnerFn) -> Self {
        FileCopy { probe, runner }
    }

    /// Copies `src` to `dst`, preferring the reflink path.
    ///
    /// # Errors
    ///
    /// [`crate::error::FsError::Copy`] (`HBR-0008`) when both the reflink attempt and the
    /// `std::fs::copy` fallback fail.
    pub fn copy_file(&self, src: &Path, dst: &Path) -> FsResult<CopyMechanism> {
        // Prefers reflink, falls back to plain copy (§5.2).
        if (self.probe)() && (self.runner)(src, dst).is_ok() {
            return Ok(CopyMechanism::Reflink);
        }
        std::fs::copy(src, dst)
            .map(|_| CopyMechanism::Fallback)
            .map_err(|e| FsError::Copy {
                src: src.to_path_buf(),
                dst: dst.to_path_buf(),
                source: e,
            })
    }
}

impl Default for FileCopy {
    fn default() -> Self {
        FileCopy::new()
    }
}

/// Probes `/bin/cp -c` once per process with a small scratch file pair.
fn real_probe() -> bool {
    static PROBED: OnceLock<bool> = OnceLock::new();
    *PROBED.get_or_init(|| {
        let seq = format!("{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("hbr-fs-probe-{seq}"));
        if std::fs::create_dir_all(&dir).is_err() {
            return false;
        }
        let src = dir.join("probe-in");
        let dst = dir.join("probe-out");
        let written = std::fs::write(&src, b"probe").is_ok();
        let cloned = written
            && Command::new("/bin/cp")
                .arg("-c")
                .arg(&src)
                .arg(&dst)
                .status()
                .is_ok_and(|status| status.success());
        let _ = std::fs::remove_dir_all(&dir);
        cloned
    })
}

fn real_runner(src: &Path, dst: &Path) -> io::Result<()> {
    let status = Command::new("/bin/cp")
        .arg("-c")
        .arg(src)
        .arg(dst)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("/bin/cp -c exited with {status}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mechanism_labels_are_distinct() {
        assert_ne!(CopyMechanism::Reflink, CopyMechanism::Fallback);
        let copy: CopyMechanism = CopyMechanism::Fallback;
        assert!(matches!(copy, CopyMechanism::Fallback));
    }
}
