//! The sandbox policy and the deterministic SBPL profile generator
//! (HM-52 A3, spike S7 / ADR-0021).
//!
//! The profile is a pure function of the declared read/write sets and the
//! fixed boilerplate: sorted token order, fixed header, no host data.
//! `sandbox-exec` applies it on macOS through the argv wrapper
//! ([`SandboxPolicy::wrap_argv`]); the text generation is fully tested on
//! Linux (it emits text, it does not touch the kernel). The runtime-floor
//! allows below cover the interpreter and the dynamic loader — the
//! practical tradeoff every seatbelt profile makes (Xcode's own script
//! sandboxing also permits toolchain reads) — while undeclared writes and
//! the network stay denied.

use std::path::{Path, PathBuf};

use crate::error::{TrustError, TrustResult};

/// The boilerplate SBPL spine every generated profile carries: deny
/// default, the interpreter's runtime floor, then the declared IO, then
/// the network deny LAST (later rules override earlier ones in SBPL, so
/// the deny pins the network down against any accidental allow).
const RUNTIME_FLOOR_READS: [&str; 7] = [
    "/usr/lib",
    "/usr/bin",
    "/bin",
    "/sbin",
    "/System",
    "/private/var/db/dyld",
    // macOS: `/bin/sh` resolves through the system select symlink.
    "/private/var/select",
];

/// The declared sandbox surface of one script record (HM-52 scope):
/// exactly the declared inputs (reads) and declared outputs (writes), as
/// repo-relative paths. The structure carries no absolute paths — the
/// profile renders them against the run's worktree root, keeping the
/// structure (and anything keyed on it) host-independent.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxPolicy {
    /// The declared inputs, repo-relative, deduplicated and sorted.
    reads: Vec<String>,
    /// The declared outputs, repo-relative, deduplicated and sorted.
    writes: Vec<String>,
}

impl SandboxPolicy {
    /// Builds the policy from a record's declared IO. Paths are validated
    /// against the hermetic rules: repo-relative, no `..` escape, no
    /// empty or whitespace-only entries.
    ///
    /// # Errors
    ///
    /// [`TrustError::ProfileRefused`] (`HBR-2806`) when a path is
    /// absolute or escapes the worktree (`..`), or is empty.
    pub fn from_declared(reads: &[String], writes: &[String]) -> TrustResult<Self> {
        Ok(SandboxPolicy {
            reads: validate(reads)?,
            writes: validate(writes)?,
        })
    }

    /// The declared inputs, sorted.
    #[must_use]
    pub fn reads(&self) -> &[String] {
        &self.reads
    }

    /// The declared outputs, sorted.
    #[must_use]
    pub fn writes(&self) -> &[String] {
        &self.writes
    }

    /// The deterministic profile text for this policy at `root` (HM-52
    /// A3: "The generated sandbox profile is deterministic and denies
    /// network and undeclared writes"). Sorted subpaths, fixed header,
    /// `deny network*` last — the same policy and root always render the
    /// same bytes.
    #[must_use]
    pub fn render(&self, root: &Path) -> String {
        use std::fmt::Write as _;
        // The kernel resolves symlinks before matching: a temp root under
        // macOS's `/var` (a link to `/private/var`) must be rendered as
        // the canonical path or every declared subpath misses. A root
        // that does not exist (the golden's synthetic `/repo`) renders
        // as given.
        let canonical;
        let root = if let Ok(path) = root.canonicalize() {
            canonical = path;
            canonical.as_path()
        } else {
            root
        };
        let mut out = String::new();
        out.push_str("(version 1)\n");
        out.push_str("; hobereau script sandbox v1 (ADR-0021): deny default,\n");
        out.push_str("; declared reads/writes only, network denied.\n");
        out.push_str("(deny default)\n");
        out.push_str("(allow process*)\n");
        // The runtime floor reads sysctl facts (page size, cpu count):
        // a Rust child aborts at startup without it under `deny default`.
        out.push_str("(allow sysctl-read)\n");
        // The interpreter runtime floor: reads only, never writes. The
        // root directory is a literal: macOS's loader stats `/` before
        // any other read and aborts the child when the profile denies it.
        out.push_str("(allow file-read*\n");
        out.push_str("       (literal \"/\")\n");
        // macOS resolves a `/var/...` argv through the `/var` symlink
        // before exec; without this literal the spawn is EPERM.
        out.push_str("       (literal \"/var\")\n");
        for path in RUNTIME_FLOOR_READS {
            let _ = writeln!(out, "       (subpath \"{path}\")");
        }
        for path in &self.reads {
            out.push_str(&subpath_line(root, path));
        }
        out.push_str(")\n");
        if self.writes.is_empty() {
            out.push_str("; no declared outputs: writes stay denied\n");
        } else {
            out.push_str("(allow file-write*\n");
            for path in &self.writes {
                out.push_str(&subpath_line(root, path));
            }
            out.push_str(")\n");
        }
        // Last rule wins in SBPL: the network deny pins the spine down.
        out.push_str("(deny network*)\n");
        out
    }

    /// The sandbox-exec wrapper argv for `argv` under `root`
    /// (ADR-0021 §2: the wrapper is argv rewriting, never a second spawn
    /// seam). On macOS the profile is applied through
    /// `sandbox-exec -p <profile>`; on every other platform the T2 lane
    /// runs `argv` unwrapped (the profile text is still generated and
    /// golden-tested; the real enforcement face is macOS CI's T3).
    #[must_use]
    pub fn wrap_argv(&self, argv: &[String], root: &Path) -> Vec<String> {
        if cfg!(target_os = "macos") {
            let profile = self.render(root);
            let mut wrapped = vec!["sandbox-exec".to_owned(), "-p".to_owned(), profile];
            wrapped.extend(argv.iter().cloned());
            wrapped
        } else {
            argv.to_vec()
        }
    }

    /// The profile digest — the content digest of the rendered text. The
    /// action key carries it as a setting so the recorded key explains
    /// which sandbox contract produced the outputs.
    #[must_use]
    pub fn profile_digest(&self, root: &Path) -> hbr_fs::Digest {
        hbr_fs::Digest::of_bytes(self.render(root).as_bytes())
    }
}

/// Renders one `(subpath "...")` line for a repo-relative path at `root`,
/// at the shared seven-space indent.
fn subpath_line(root: &Path, rel: &str) -> String {
    let joined = root.join(rel);
    format!("       (subpath \"{}\")\n", joined.display())
}

/// Validates one declared-path list: repo-relative, no escape, non-empty,
/// deduplicated and sorted.
fn validate(paths: &[String]) -> TrustResult<Vec<String>> {
    let mut seen = std::collections::BTreeSet::new();
    for path in paths {
        if path.trim().is_empty() {
            return Err(TrustError::ProfileRefused {
                detail: "a declared path is empty".to_owned(),
            });
        }
        let candidate = PathBuf::from(path);
        if candidate.is_absolute() {
            return Err(TrustError::ProfileRefused {
                detail: format!("declared path {path:?} is absolute"),
            });
        }
        if candidate
            .components()
            .any(|c| c == std::path::Component::ParentDir)
        {
            return Err(TrustError::ProfileRefused {
                detail: format!("declared path {path:?} escapes the worktree"),
            });
        }
        seen.insert(path.clone());
    }
    Ok(seen.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_paths_deduplicate_and_sort() {
        let policy = SandboxPolicy::from_declared(
            &["b.txt".to_owned(), "a.txt".to_owned(), "b.txt".to_owned()],
            &[],
        )
        .expect("valid");
        assert_eq!(policy.reads(), ["a.txt", "b.txt"]);
        assert_eq!(policy.writes(), &[] as &[String]);
    }

    #[test]
    fn absolute_and_escaping_paths_are_refused() {
        let absolute = SandboxPolicy::from_declared(&["/etc/passwd".to_owned()], &[]);
        assert_eq!(
            absolute
                .expect_err("absolute refuses")
                .diagnostic()
                .code()
                .to_string(),
            "HBR-2806"
        );
        let escaping = SandboxPolicy::from_declared(&["../outside".to_owned()], &[]);
        assert_eq!(
            escaping
                .expect_err("escape refuses")
                .diagnostic()
                .code()
                .to_string(),
            "HBR-2806"
        );
    }
}
