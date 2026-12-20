//! The `hobereau verify` command (HM-31; ROADMAP A.7): the R0 claim made
//! executable — "same sources at two checkout roots on one host produce
//! identical final binaries" (A.7's reproducibility table, gate G5
//! `r0_*`). The command builds the worktree root, copies the package
//! inputs into a scratch mirror checkout at a different path, rebuilds
//! there on a **cold** cache (the mirror's own CAS under the verify
//! scratch, so the tools re-run instead of replaying the original's
//! cache — a cache replay would make every build trivially "identical"
//! and hide non-determinism) and diffs the per-target output digests.
//! `reproducible: false` is an R0 regression: stop-ship (the milestone's
//! risk table), exit 1 with the differing targets listed.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::error::{CliError, CliResult};
use crate::pipeline::{self, Pipeline};

/// The directories a verify mirror never copies: the previous build's
/// outputs (`build`), the per-repo state (`.hobereau`), the VCS internals
/// (`.git`) and — when the cache lives inside the worktree root — the
/// cache itself (the mirror and its cold CAS live under it).
const MIRROR_EXCLUDED: [&str; 3] = ["build", ".hobereau", ".git"];

/// Copies the package inputs of `root` into `mirror_root` (a fresh
/// checkout at a different path, `HBR-0903`'s registered subject): every
/// regular file from a sorted walk, preserving relative paths, except the
/// excluded directories and `excluded_root` (the cache, when it lives
/// under `root`). Returns the copied file count.
///
/// # Errors
///
/// [`CliError::VerifyMirror`] when the walk or a copy fails — the mirror
/// cannot be trusted half-copied, so the command aborts.
pub fn mirror_inputs(
    root: &Path,
    mirror_root: &Path,
    excluded_root: Option<&Path>,
) -> CliResult<usize> {
    let tokens = hbr_fs::walk_sorted(root).map_err(|error| CliError::VerifyMirror {
        detail: format!("cannot walk {}: {error}", root.display()),
    })?;
    let excluded_roots: Vec<PathBuf> = MIRROR_EXCLUDED
        .iter()
        .map(|relative| root.join(relative))
        .chain(excluded_root.map(Path::to_path_buf))
        .collect();
    let mut copied = 0usize;
    for token in tokens {
        let source = root.join(token.as_path());
        if !source.is_file() {
            continue;
        }
        if excluded_roots
            .iter()
            .any(|excluded| source.starts_with(excluded))
        {
            continue;
        }
        let destination = mirror_root.join(token.as_path());
        let parent = destination.parent().unwrap_or(mirror_root);
        std::fs::create_dir_all(parent).map_err(|error| CliError::VerifyMirror {
            detail: format!("cannot create {}: {error}", parent.display()),
        })?;
        std::fs::copy(&source, &destination).map_err(|error| CliError::VerifyMirror {
            detail: format!("cannot copy {}: {error}", source.display()),
        })?;
        copied += 1;
    }
    Ok(copied)
}

/// One target's cross-root digest comparison: the name and the binary and
/// bundle digests from both checkout roots (`null` when a summary does
/// not carry the target).
struct TargetCompare {
    name: String,
    digest: Option<String>,
    mirror_digest: Option<String>,
    bundle_digest: Option<String>,
    mirror_bundle_digest: Option<String>,
}

impl TargetCompare {
    /// Whether the two roots disagree: any digest pair that is both
    /// present and unequal, or a target one root failed to produce.
    fn differs(&self) -> bool {
        match (
            &self.digest,
            &self.mirror_digest,
            &self.bundle_digest,
            &self.mirror_bundle_digest,
        ) {
            (Some(a), Some(b), Some(c), Some(d)) => a != b || c != d,
            _ => true,
        }
    }

    /// The JSON object the verify summary carries.
    fn to_json(&self) -> Value {
        serde_json::json!({
            "name": self.name,
            "digest": self.digest,
            "mirror_digest": self.mirror_digest,
            "bundle_digest": self.bundle_digest,
            "mirror_bundle_digest": self.mirror_bundle_digest,
        })
    }
}

/// Reads one target's `(binary digest, bundle digest)` out of a build
/// summary (HM-30's `target_output_summaries` shape).
fn target_digests(summary: &Value, name: &str) -> Option<(String, String)> {
    let targets = summary["targets"].as_array()?;
    let target = targets.iter().find(|target| target["name"] == name)?;
    Some((
        target["binary_digest"].as_str().expect("digest").to_owned(),
        target["bundle_digest"].as_str().expect("digest").to_owned(),
    ))
}

/// `hobereau verify` (HM-31 A1/A4): build the root, mirror the package
/// inputs to a scratch checkout at a different path, rebuild the mirror
/// on a cold cache with the same driver (the same tools run), and diff
/// the per-target binary and bundle digests. The JSON verdict is
/// `{command, mirror, reproducible, differing, targets}`; the CLI maps
/// `reproducible: false` to exit 1 (A.11 failure — an R0 regression is
/// stop-ship) while still printing the one final JSON object.
///
/// # Errors
///
/// [`CliError::VerifyMirror`] (`HBR-0903`) when the scratch checkout
/// cannot be prepared; build failures ride through as their own
/// diagnostics.
pub fn verify(pipeline: &Pipeline) -> CliResult<Value> {
    let mirror_root = pipeline.cache_dir.join("tmp").join("verify-mirror");
    let mirror_cache = pipeline.cache_dir.join("tmp").join("verify-cache");
    reset_scratch(&mirror_root)?;
    reset_scratch(&mirror_cache)?;
    // The cache participates in the exclusions only when it lives inside
    // the worktree root (the tests' per-root cache); a cache outside the
    // root (the default `~/.cache/hobereau`) needs no exclusion.
    let excluded_cache = pipeline.cache_dir.strip_prefix(&pipeline.root).ok();
    let copied = mirror_inputs(&pipeline.root, &mirror_root, excluded_cache)?;

    // The original build (its own cache, warm or cold as the caller set
    // it) and the mirror build (cold cache, same driver — the same tool
    // invocations at a different checkout root).
    let original = pipeline::build(pipeline)?;
    let mirror_pipeline = Pipeline {
        root: mirror_root.clone(),
        driver: Arc::clone(&pipeline.driver),
        env: pipeline.env.clone(),
        jobs: pipeline.jobs,
        cache_dir: mirror_cache,
        backend: pipeline.backend,
        verify_cas: false,
        swift_incremental: pipeline.swift_incremental,
        progress: pipeline.progress.clone(),
        chaos: None,
        unstable_features: pipeline.unstable_features.clone(),
    };
    let mirror = pipeline::build(&mirror_pipeline)?;

    // The comparison: every target of the original summary against the
    // mirror summary, binary and bundle digests both.
    let original_targets = original["targets"].as_array().cloned().unwrap_or_default();
    let mut targets = Vec::with_capacity(original_targets.len());
    let mut differing = Vec::new();
    for target in &original_targets {
        let Some(name) = target["name"].as_str().map(ToOwned::to_owned) else {
            return Err(CliError::Orchestration {
                detail: "a build summary carries a nameless target".to_owned(),
            });
        };
        let original_pair = target_digests(&original, &name);
        let mirror_pair = target_digests(&mirror, &name);
        let compare = TargetCompare {
            digest: original_pair.as_ref().map(|(digest, _)| digest.clone()),
            mirror_digest: mirror_pair.as_ref().map(|(digest, _)| digest.clone()),
            bundle_digest: original_pair.as_ref().map(|(_, digest)| digest.clone()),
            mirror_bundle_digest: mirror_pair.as_ref().map(|(_, digest)| digest.clone()),
            name: name.clone(),
        };
        if compare.differs() {
            differing.push(name);
        }
        targets.push(compare.to_json());
    }
    differing.sort();
    let reproducible = differing.is_empty();
    Ok(serde_json::json!({
        "command": "verify",
        "mirror": mirror_root.display().to_string(),
        "copied_inputs": copied,
        "reproducible": reproducible,
        "differing": differing,
        "targets": targets,
    }))
}

/// Recreates an empty scratch directory (`HBR-0903` on failure): a stale
/// scratch from a previous verify is removed, never reused.
fn reset_scratch(dir: &Path) -> CliResult<()> {
    if dir.exists() {
        std::fs::remove_dir_all(dir).map_err(|error| CliError::VerifyMirror {
            detail: format!("cannot reset the scratch root {}: {error}", dir.display()),
        })?;
    }
    std::fs::create_dir_all(dir).map_err(|error| CliError::VerifyMirror {
        detail: format!("cannot create the scratch root {}: {error}", dir.display()),
    })
}
