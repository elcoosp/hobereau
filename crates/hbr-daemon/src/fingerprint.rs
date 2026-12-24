//! HM-58: the build fingerprint and the warm-daemon no-change fast path.
//!
//! `BuildFingerprint` digests the four inputs the plan names — the state
//! generation (the watcher's invalidation counter), the toolchain
//! fingerprint, the manifest/config digests and the env whitelist — so a
//! warm daemon answers "up to date" in O(1) with zero stat calls when the
//! watcher has delivered no events (A1). Every field is already cached on
//! the warm [`crate::state::RepoState`], so computing a fingerprint touches
//! no filesystem path and issues no syscall: the only IO is the caller's
//! re-validation, which the fast path skips on a hit.
//!
//! The fingerprint is the equivalence gate the FENCE names: a shortcut is
//! correct only while the fingerprint is stable, and the fingerprint is
//! stable only while every build-affecting input is stable. A watcher
//! invalidation bumps the state generation (the [`Invalidation`] seam), a
//! manifest re-validation that sees new bytes changes a manifest digest,
//! and a changed whitelisted env value changes the env digest — each busts
//! the fingerprint and forces a real build, never a stale up-to-date.
//!
//! [`Invalidation`]: crate::watch::Invalidation

use std::collections::BTreeMap;
use std::path::Path;

use hbr_fs::Digest;

/// The environment keys whose values change a build's output and so enter
/// the fingerprint (the plan's "env whitelist"). Sorted and deduped at
/// construction; fail-closed: a key not whitelisted never enters the
/// fingerprint, a whitelisted key with a changed value busts it.
///
/// The default set is the build-affecting slice the toolchain probe and the
/// planner consume: the toolchain roots (`DEVELOPER_DIR`, `SDKROOT`,
/// `TOOLCHAINS`), the hermeticity knobs (`HOME`, `PATH`) and the daemon
/// guard (`HBR_NO_DAEMON`). An operator may widen it with
/// [`EnvWhitelist::from_keys`] for a project whose build reads extra env.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvWhitelist {
    keys: Vec<String>,
}

impl EnvWhitelist {
    /// The default build-affecting env keys (see the type docs).
    #[must_use]
    pub fn default_build() -> Self {
        Self::from_keys([
            "DEVELOPER_DIR",
            "SDKROOT",
            "TOOLCHAINS",
            "HOME",
            "PATH",
            "HBR_NO_DAEMON",
        ])
    }

    /// A whitelist from an iterator of keys (deduped, sorted). A duplicate
    /// or unsorted iterator is normalized; the order is the fingerprint
    /// order, never the construction order.
    #[must_use]
    pub fn from_keys<I, S>(keys: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut keys: Vec<String> = keys.into_iter().map(Into::into).collect();
        keys.sort();
        keys.dedup();
        Self { keys }
    }

    /// The digest of the whitelisted slice of `env`. A key absent from
    /// `env` digests as the empty string, so a present-to-absent transition
    /// (an env var unset between builds) busts the fingerprint rather than
    /// passing silently.
    #[must_use]
    pub fn digest_of(&self, env: &BTreeMap<String, String>) -> Digest {
        let mut bytes = Vec::new();
        for key in &self.keys {
            bytes.extend_from_slice(key.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(env.get(key).map_or("", String::as_str).as_bytes());
            bytes.push(b'\n');
        }
        Digest::of_bytes(&bytes)
    }

    /// The whitelisted keys (sorted, deduped), in fingerprint order.
    #[must_use]
    pub fn keys(&self) -> &[String] {
        &self.keys
    }
}

/// The directories the source signature never walks: build output, VCS
/// state and dependency caches change constantly and never prove a build
/// input changed.
const SIGNATURE_SKIP: [&str; 9] = [
    ".build",
    ".cache",
    ".git",
    ".hobereau",
    "DerivedData",
    "build",
    "node_modules",
    "target",
    "vendor",
];

/// The stat signature of a project's source tree: a BLAKE3 digest over the
/// sorted `(relative path, mtime nanos, size)` triples of every file under
/// `root` outside [`SIGNATURE_SKIP`]. The warm fast path verifies it before
/// answering "up to date": the watcher's event source (`FSEvents` on macOS)
/// delivers asynchronously and coalesced, so an empty queue cannot prove
/// the tree is unchanged — an edit evicted a second later would otherwise
/// be answered from the previous build. A missing or unreadable root
/// yields `None`, which never matches a recorded signature.
#[must_use]
pub fn source_signature(root: &Path) -> Option<Digest> {
    let mut entries: Vec<(String, u128, u64)> = Vec::new();
    collect_signature(root, root, &mut entries)?;
    entries.sort();
    let mut bytes = Vec::new();
    for (path, mtime_nanos, size) in entries {
        bytes.extend_from_slice(path.as_bytes());
        bytes.push(b'\n');
        bytes.extend_from_slice(&mtime_nanos.to_le_bytes());
        bytes.extend_from_slice(&size.to_le_bytes());
    }
    Some(Digest::of_bytes(&bytes))
}

fn collect_signature(
    root: &Path,
    dir: &Path,
    entries: &mut Vec<(String, u128, u64)>,
) -> Option<()> {
    let node = |name: &std::ffi::OsString| name.to_string_lossy().into_owned();
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let name = node(&entry.file_name());
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path).ok()?;
        if metadata.is_dir() {
            if SIGNATURE_SKIP.contains(&name.as_str()) {
                continue;
            }
            collect_signature(root, &path, entries)?;
        } else if metadata.is_file() {
            let relative = path.strip_prefix(root).ok()?.to_string_lossy().into_owned();
            let mtime = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |duration| duration.as_nanos());
            entries.push((relative, mtime, metadata.len()));
        }
    }
    Some(())
}

impl Default for EnvWhitelist {
    fn default() -> Self {
        Self::default_build()
    }
}

/// The inputs to a [`BuildFingerprint`] (HM-58 scope, verbatim): the state
/// generation, the toolchain fingerprint, the manifest digests and the env
/// whitelist's digest of the request env. Every field is borrowed from the
/// warm `RepoState`, so building the input allocates only the borrow.
#[derive(Clone, Debug)]
pub struct FingerprintInput<'a> {
    /// The watcher's invalidation counter (bumped by every
    /// [`Invalidation`](crate::watch::Invalidation); stable ⇒ no events
    /// since the last build).
    pub state_generation: u64,
    /// The toolchain probe's fingerprint (`None` before the first probe —
    /// a cold state that always misses until a probe runs).
    pub toolchain_fingerprint: Option<&'a str>,
    /// The repo-relative manifest file → digest map (the parsed-state
    /// pins: `hobereau.toml`, `Package.swift`, `project.pbxproj`). Sorted
    /// by the `BTreeMap` key order.
    pub manifest_digests: &'a BTreeMap<String, String>,
    /// The env whitelist's digest of the request env.
    pub env_digest: &'a Digest,
}

/// The build fingerprint: a BLAKE3 digest over the four plan-named inputs,
/// rendered as hex for the wire and the log. Opaque — equality is the only
/// operation (the fast path compares it to the last-recorded one). Two
/// builds with the same fingerprint are equivalent by construction; a drift
/// in any input changes the digest and forces a real build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuildFingerprint(Digest);

impl BuildFingerprint {
    /// Computes the fingerprint over `input` (zero stat calls: every field
    /// is already cached on the warm `RepoState`). The domain tag
    /// `hm58-fingerprint-v1` separates this digest from every other BLAKE3
    /// in the workspace so a collision with a content digest is impossible.
    #[must_use]
    pub fn of(input: &FingerprintInput) -> Self {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(b"hm58-fingerprint-v1\n");
        bytes.extend_from_slice(&input.state_generation.to_le_bytes());
        bytes.push(b'\n');
        match input.toolchain_fingerprint {
            Some(fp) => bytes.extend_from_slice(fp.as_bytes()),
            None => bytes.extend_from_slice(b"<unprobed>"),
        }
        bytes.push(b'\n');
        for (path, digest) in input.manifest_digests {
            bytes.extend_from_slice(path.as_bytes());
            bytes.push(b'=');
            bytes.extend_from_slice(digest.as_bytes());
            bytes.push(b'\n');
        }
        bytes.push(b'\n');
        bytes.extend_from_slice(input.env_digest.as_bytes());
        Self(Digest::of_bytes(&bytes))
    }

    /// The hex rendering (the `UpToDate` frame's provenance field).
    #[must_use]
    pub fn to_hex(&self) -> String {
        self.0.to_hex()
    }
}

/// The warm fast-path verdict: [`FastPathVerdict::UpToDate`] when the
/// fingerprint matches the last-recorded one (no watcher events, no env,
/// manifest or probe drift), or [`FastPathVerdict::Miss`] carrying the
/// freshly-computed fingerprint the caller records after the real build.
///
/// `Miss` is not an error: it is the cold path and the post-invalidation
/// path. The caller records the miss's fingerprint on the warm state so the
/// next consult (with no intervening event) hits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FastPathVerdict {
    /// The warm state matches: answer up to date, zero stat calls, zero
    /// build child (A1). The fingerprint is the provenance the daemon
    /// echoes in the `UpToDate` frame.
    UpToDate {
        /// The matching fingerprint.
        fingerprint: BuildFingerprint,
    },
    /// The fingerprint drifted (or this is the first consult): the caller
    /// re-validates and runs the build, then records the fingerprint.
    Miss {
        /// The freshly-computed fingerprint to record.
        fingerprint: BuildFingerprint,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The fingerprint is deterministic: the same inputs digest to the
    /// same hex, and the domain tag separates it from a raw content digest.
    #[test]
    fn fingerprint_is_deterministic_and_domained() {
        let manifests = BTreeMap::from([("hobereau.toml".to_owned(), "abc".to_owned())]);
        let env_digest = EnvWhitelist::default_build().digest_of(&BTreeMap::new());
        let input = FingerprintInput {
            state_generation: 7,
            toolchain_fingerprint: Some("tc"),
            manifest_digests: &manifests,
            env_digest: &env_digest,
        };
        let a = BuildFingerprint::of(&input).to_hex();
        let b = BuildFingerprint::of(&input).to_hex();
        assert_eq!(a, b, "the same inputs digest to the same hex");
        assert_ne!(
            a,
            Digest::of_bytes(b"hm58-fingerprint-v1").to_hex(),
            "the domain tag separates the fingerprint from a raw digest"
        );
    }

    /// A generation bump changes the fingerprint (the watcher seam).
    #[test]
    fn generation_bump_changes_the_fingerprint() {
        let manifests = BTreeMap::new();
        let env_digest = EnvWhitelist::default_build().digest_of(&BTreeMap::new());
        let before = BuildFingerprint::of(&FingerprintInput {
            state_generation: 0,
            toolchain_fingerprint: None,
            manifest_digests: &manifests,
            env_digest: &env_digest,
        });
        let after = BuildFingerprint::of(&FingerprintInput {
            state_generation: 1,
            toolchain_fingerprint: None,
            manifest_digests: &manifests,
            env_digest: &env_digest,
        });
        assert_ne!(before, after, "a generation bump busts the fingerprint");
    }

    /// The env whitelist is sorted and deduped at construction.
    #[test]
    fn env_whitelist_is_sorted_and_deduped() {
        let wl = EnvWhitelist::from_keys(["B", "A", "B", "A"]);
        assert_eq!(wl.keys(), &["A".to_owned(), "B".to_owned()]);
    }

    /// A present-to-absent env transition busts the env digest.
    #[test]
    fn absent_env_key_busts_the_digest() {
        let wl = EnvWhitelist::from_keys(["DEVELOPER_DIR"]);
        let mut with = BTreeMap::new();
        with.insert("DEVELOPER_DIR".to_owned(), "/x".to_owned());
        let without = BTreeMap::new();
        assert_ne!(
            wl.digest_of(&with),
            wl.digest_of(&without),
            "an unset whitelisted key busts the env digest"
        );
    }
}
