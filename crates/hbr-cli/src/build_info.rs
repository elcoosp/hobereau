//! The build-time git resolution shared between `build.rs` and the crate
//! (HM-32 A2: the version report carries the baked commit sha).
//!
//! Pure `std`: no process spawns (HM-07 A1 — this file is compiled into
//! `build.rs` via `#[path]`), no external crates, nothing environment- or
//! time-dependent beyond the checkout itself. `build.rs` calls
//! [`resolve_git_sha`] once and bakes the result as `HBR_BUILD_SHA`; the
//! crate re-exposes it for the T1 tests through this module.

use std::path::Path;

/// Resolves the checked-out commit from the `.git` directory without
/// spawning `git`: `.git/HEAD` → symbolic ref → loose ref file, then the
/// `packed-refs` fallback. A detached `HEAD` is read directly.
///
/// Returns `None` when no `.git` directory exists (a release tarball) or
/// when the reference chain does not resolve to a full 40-hex sha — the
/// caller then bakes the literal `unknown` instead of a wrong value.
#[must_use]
pub fn resolve_git_sha(repo_root: &Path) -> Option<String> {
    let git = repo_root.join(".git");
    let head = std::fs::read_to_string(git.join("HEAD")).ok()?;
    let head = head.trim();
    if let Some(reference) = head.strip_prefix("ref: ") {
        let reference = reference.trim();
        if let Ok(sha) = std::fs::read_to_string(git.join(reference)) {
            let sha = sha.trim();
            if is_full_sha(sha) {
                return Some(sha.to_owned());
            }
        }
        let packed = std::fs::read_to_string(git.join("packed-refs")).ok()?;
        for line in packed.lines() {
            let Some((sha, ref_name)) = line.split_once(' ') else {
                continue;
            };
            if ref_name.trim() == reference && is_full_sha(sha.trim()) {
                return Some(sha.trim().to_owned());
            }
        }
        None
    } else if is_full_sha(head) {
        Some(head.to_owned())
    } else {
        None
    }
}

/// A full (non-abbreviated) lowercase-or-uppercase hex object id.
fn is_full_sha(value: &str) -> bool {
    value.len() == 40 && value.chars().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;

    /// A scratch `.git` fixture directory.
    fn fixture(label: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("hbr-cli-build-info-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("fixture dir");
        dir
    }

    #[test]
    fn symbolic_head_resolves_the_loose_ref() {
        let root = fixture("loose");
        fs::create_dir_all(root.join(".git/refs/heads")).expect("refs dir");
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        fs::write(
            root.join(".git/refs/heads/main"),
            "58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d2c3b4a5b\n",
        )
        .expect("loose ref");
        assert_eq!(
            resolve_git_sha(&root).as_deref(),
            Some("58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d2c3b4a5b"),
            "the loose ref file carries the commit"
        );
    }

    #[test]
    fn symbolic_head_falls_back_to_packed_refs() {
        let root = fixture("packed");
        fs::create_dir_all(root.join(".git/refs/heads")).expect("refs dir");
        fs::write(root.join(".git/HEAD"), "ref: refs/heads/main\n").expect("HEAD");
        fs::write(
            root.join(".git/packed-refs"),
            "# pack-refs with: peeled fully-peeled sorted \n\
             1111111111111111111111111111111111111111 refs/heads/other\n\
             2c3b4a5b58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d refs/heads/main\n",
        )
        .expect("packed-refs");
        assert_eq!(
            resolve_git_sha(&root).as_deref(),
            Some("2c3b4a5b58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d"),
            "the packed-refs entry for the symbolic ref wins"
        );
    }

    #[test]
    fn detached_head_is_read_directly_and_garbage_resolves_to_none() {
        let root = fixture("detached");
        fs::create_dir_all(root.join(".git")).expect("git dir");
        fs::write(
            root.join(".git/HEAD"),
            "58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d2c3b4a5b\n",
        )
        .expect("detached HEAD");
        assert_eq!(
            resolve_git_sha(&root).as_deref(),
            Some("58cf8f9c3f9f2b6e1a4d0c7b8a9e0f1d2c3b4a5b"),
            "a detached HEAD carries the sha directly"
        );

        let broken = fixture("broken");
        fs::create_dir_all(broken.join(".git")).expect("git dir");
        fs::write(broken.join(".git/HEAD"), "ref: refs/heads/missing\n").expect("HEAD");
        assert_eq!(
            resolve_git_sha(&broken),
            None,
            "an unresolvable reference is None, never a wrong sha"
        );

        let empty = fixture("empty");
        assert_eq!(
            resolve_git_sha(&empty),
            None,
            "no .git is None (release tarball)"
        );
    }
}
