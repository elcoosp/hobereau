//! The golden-file harness (§12 HM-08): compare-or-update helpers shared
//! by every crate's golden tests. Goldens update only when
//! `HBR_UPDATE_GOLDENS=1` (A3); a mismatch fails with `HBR-0303` carrying
//! expected/actual BLAKE3 digests and leaves the file untouched.

use std::path::Path;

use serde_json::Value;

use crate::error::{FixturesError, FixturesResult};

/// How the harness treats a golden comparison.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GoldenMode {
    /// Compare against the golden file; a mismatch is
    /// [`FixturesError::GoldenMismatch`].
    Compare,
    /// Overwrite the golden file with the rendered bytes.
    Update,
}

impl GoldenMode {
    /// Reads `HBR_UPDATE_GOLDENS` from the process env: exactly `1`
    /// selects [`GoldenMode::Update`], every other value — including
    /// unset — compares. Tests that cannot touch the process env pass an
    /// explicit mode to [`golden_check_str_with`] instead.
    #[must_use]
    pub fn from_env() -> Self {
        if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
            GoldenMode::Update
        } else {
            GoldenMode::Compare
        }
    }
}

/// Golden-checks a rendered string, mode read from `HBR_UPDATE_GOLDENS`.
///
/// # Errors
///
/// [`FixturesError::GoldenMismatch`] on a differing render (compare mode),
/// [`FixturesError::GoldenIo`] on read/write failures.
pub fn golden_check_str(path: &Path, rendered: &str) -> FixturesResult<()> {
    golden_check_str_with(path, rendered, GoldenMode::from_env())
}

/// Golden-checks a rendered string under an explicit mode (safe for tests:
/// no process env mutation needed).
///
/// # Errors
///
/// [`FixturesError::GoldenMismatch`] on a differing render (compare mode),
/// [`FixturesError::GoldenIo`] on read/write failures.
pub fn golden_check_str_with(path: &Path, rendered: &str, mode: GoldenMode) -> FixturesResult<()> {
    golden_check(path, rendered.as_bytes(), mode)
}

/// Golden-checks pretty-rendered JSON (two-space indent, sorted field
/// order as produced by `serde_json`, trailing newline).
///
/// # Errors
///
/// [`FixturesError::InvalidInput`] when `value` cannot serialize,
/// [`FixturesError::GoldenMismatch`] on a differing render (compare mode),
/// [`FixturesError::GoldenIo`] on read/write failures.
pub fn golden_check_pretty_json(
    path: &Path,
    value: &Value,
    mode: GoldenMode,
) -> FixturesResult<()> {
    let rendered =
        serde_json::to_string_pretty(value).map_err(|error| FixturesError::InvalidInput {
            detail: format!("golden value cannot serialize to JSON: {error}"),
        })?;
    golden_check_str_with(path, &rendered, mode)
}

/// Normalizes golden bytes to end with exactly one newline: text goldens
/// are compared newline-terminated regardless of editor quirks.
fn normalize(bytes: &[u8]) -> Vec<u8> {
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
        end -= 1;
    }
    let mut normalized = bytes[..end].to_vec();
    normalized.push(b'\n');
    normalized
}

fn golden_check(path: &Path, rendered: &[u8], mode: GoldenMode) -> FixturesResult<()> {
    match mode {
        GoldenMode::Update => {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|source| FixturesError::GoldenIo {
                    path: path.to_path_buf(),
                    source,
                })?;
            }
            std::fs::write(path, normalize(rendered)).map_err(|source| {
                FixturesError::GoldenIo {
                    path: path.to_path_buf(),
                    source,
                }
            })?;
            Ok(())
        }
        GoldenMode::Compare => {
            let golden = std::fs::read(path).map_err(|source| FixturesError::GoldenIo {
                path: path.to_path_buf(),
                source,
            })?;
            let expected = normalize(&golden);
            let actual = normalize(rendered);
            if expected != actual {
                return Err(FixturesError::GoldenMismatch {
                    path: path.to_path_buf(),
                    expected: blake3::hash(&expected).to_string(),
                    actual: blake3::hash(&actual).to_string(),
                });
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ends_with_one_newline() {
        assert_eq!(normalize(b""), b"\n");
        assert_eq!(normalize(b"v1"), b"v1\n");
        assert_eq!(normalize(b"v1\n"), b"v1\n");
        assert_eq!(normalize(b"v1\r\n"), b"v1\n");
        assert_eq!(normalize(b"v1\n\n"), b"v1\n");
    }
}
