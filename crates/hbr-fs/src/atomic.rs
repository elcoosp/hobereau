//! Atomic file writes with an explicit durability policy
//! (docs/ARCHITECTURE.md A.6; milestones/HM-05.md scope: "`Durability`
//! {None, `File`, `FileAndParentDir`} for `write_atomic`; `fsync` seam
//! injectable for tests").

use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{FsResult, io_atomic};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// How much durability `write_atomic_with` promises for the bytes it
/// renamed into place.
///
/// - [`Durability::None`]: no fsync — fastest, for scratch data that may be
///   lost on a crash (the v1 audit F7: always-sync is "too slow for
///   scratch").
/// - [`Durability::File`]: the file is fsynced before the rename — the
///   historical `write_atomic` contract, for content that must never be
///   partially visible.
/// - [`Durability::FileAndParentDir`]: the file *and* its parent directory
///   are fsynced (after the rename) — the state-store level, so the rename
///   itself survives a power cut.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Durability {
    /// No fsync at all.
    #[default]
    None,
    /// fsync the file before the rename.
    File,
    /// fsync the file before the rename and the parent directory after it.
    FileAndParentDir,
}

/// The fsync seam: syncs whatever `path` names (a file or a directory).
/// The real seam opens the path and calls `sync_all`; tests inject a
/// recording closure to verify the durability contract (HM-05 A5).
pub type SyncSeam = Arc<dyn Fn(&Path) -> std::io::Result<()> + Send + Sync>;

/// The real fsync seam: open the path and `sync_all` it. Works for files
/// and, on Linux, for directory descriptors as well.
#[must_use]
pub fn real_sync() -> SyncSeam {
    Arc::new(|path: &Path| std::fs::File::open(path)?.sync_all())
}

/// Writes `bytes` to `path` atomically at the [`Durability::File`] level
/// (the historical contract): the payload lands in a unique temp file in the
/// same directory, is flushed and fsynced, and is renamed over `path`.
///
/// For the other durability levels use [`write_atomic_with`] with an
/// explicit [`Durability`] and [`real_sync`].
///
/// Temp file names carry the process id and a sequence counter; they are
/// scratch names only and never enter any content-addressed key.
///
/// # Errors
///
/// [`crate::error::FsError::AtomicWrite`] (`HBR-0006`) when creating,
/// writing or renaming the temp file fails; the temp file is removed
/// best-effort.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> FsResult<()> {
    write_atomic_with(path, bytes, Durability::File, &real_sync())
}

/// Writes `bytes` to `path` atomically under `durability`, syncing through
/// `sync` (HM-05 A5: "`write_atomic` with `FileAndParentDir` fsyncs the
/// parent directory (verified through the injectable sync seam)").
///
/// # Errors
///
/// [`crate::error::FsError::AtomicWrite`] (`HBR-0006`) when creating,
/// writing, syncing or renaming the temp file fails; the temp file is
/// removed best-effort.
pub fn write_atomic_with(
    path: &Path,
    bytes: &[u8],
    durability: Durability,
    sync: &SyncSeam,
) -> FsResult<()> {
    let dir = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let file_name = path
        .file_name()
        .map_or_else(|| "file".to_owned(), |n| n.to_string_lossy().into_owned());
    let temp = dir.join(format!(
        ".{file_name}.hbr-tmp-{}-{}",
        std::process::id(),
        TMP_SEQ.fetch_add(1, Ordering::Relaxed)
    ));

    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::File::create_new(&temp)?;
        file.write_all(bytes)?;
        drop(file);
        if matches!(durability, Durability::File | Durability::FileAndParentDir) {
            sync(&temp)?;
        }
        std::fs::rename(&temp, path)?;
        if matches!(durability, Durability::FileAndParentDir) {
            sync(dir)?;
        }
        Ok(())
    })();

    match write_result {
        Ok(()) => Ok(()),
        Err(source) => {
            let _ = std::fs::remove_file(&temp);
            Err(io_atomic(path, source))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn temp_name_is_hidden_and_unique_per_call() {
        let dir = std::env::temp_dir().join(format!("hbr-fs-atomic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let target = dir.join("t.bin");
        write_atomic(&target, b"a").expect("write 1");
        write_atomic(&target, b"b").expect("write 2");
        let names: Vec<String> = std::fs::read_dir(&dir)
            .expect("read dir")
            .filter_map(std::result::Result::ok)
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["t.bin".to_owned()]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn durability_none_syncs_nothing() {
        let dir = std::env::temp_dir().join(format!("hbr-fs-atomic-none-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let calls: std::sync::Arc<Mutex<Vec<String>>> = std::sync::Arc::new(Mutex::new(Vec::new()));
        let recorder = std::sync::Arc::clone(&calls);
        let seam: SyncSeam = std::sync::Arc::new(move |path: &Path| {
            recorder
                .lock()
                .expect("lock")
                .push(path.display().to_string());
            Ok(())
        });
        let target = dir.join("scratch.bin");
        write_atomic_with(&target, b"n", Durability::None, &seam).expect("write");
        assert_eq!(calls.lock().expect("lock").len(), 0);
        assert_eq!(std::fs::read(&target).expect("read"), b"n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_sync_works_on_files_and_directories() {
        let dir = std::env::temp_dir().join(format!("hbr-fs-atomic-real-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let file = dir.join("f.bin");
        std::fs::write(&file, b"x").expect("file");
        real_sync()(&file).expect("file sync");
        real_sync()(&dir).expect("dir sync");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
