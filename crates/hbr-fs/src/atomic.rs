//! Atomic file writes: temp file + rename (docs/ARCHITECTURE.md §3 hbr-fs).

use std::io::Write;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{FsResult, io_atomic};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Writes `bytes` to `path` atomically: the payload lands in a unique temp
/// file in the same directory (so the rename stays on one filesystem), is
/// flushed, and is renamed over `path`. A failed write never leaves a
/// partial file at `path`.
///
/// Temp file names carry the process id and a sequence counter; they are
/// scratch names only and never enter any content-addressed key.
///
/// # Errors
///
/// [`crate::error::FsError::AtomicWrite`] (`HBR-0006`) when creating, writing or renaming
/// the temp file fails; the temp file is removed best-effort.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> FsResult<()> {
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
        file.sync_all()?;
        drop(file);
        std::fs::rename(&temp, path)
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
}
