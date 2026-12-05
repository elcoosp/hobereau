//! Sorted directory walks (docs/ARCHITECTURE.md §5.1: "all directory
//! iteration is sorted (`walkdir` + `sort_by`) before use").

use std::path::Path;

use walkdir::WalkDir;

use crate::error::{FsResult, io_walk};
use crate::token::PathToken;

/// Walks `root` recursively and returns every entry (directories included)
/// below it as [`PathToken`]s, sorted lexicographically by token. The root
/// itself is not part of the result.
///
/// # Errors
///
/// [`crate::error::FsError::Walk`] (`HBR-0007`) when the traversal itself fails (missing
/// or unreadable root, permission error).
pub fn walk_sorted(root: &Path) -> FsResult<Vec<PathToken>> {
    let mut tokens = Vec::new();
    for entry in WalkDir::new(root) {
        let entry = entry.map_err(|e| {
            let message = e.to_string();
            io_walk(
                root,
                e.into_io_error()
                    .unwrap_or_else(|| std::io::Error::other(message)),
            )
        })?;
        if entry.depth() == 0 {
            continue; // the root itself is never a token
        }
        let rel = entry.path().strip_prefix(root).map_err(|_| {
            io_walk(
                root,
                std::io::Error::other("walkdir entry escaped the root"),
            )
        })?;
        tokens.push(PathToken::new(rel)?);
    }
    tokens.sort();
    Ok(tokens)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_root_walk_reports_the_root_path() {
        let ghost = Path::new("/definitely/missing/root");
        let error = walk_sorted(ghost).expect_err("missing root");
        assert!(error.to_string().contains("/definitely/missing/root"));
    }
}
