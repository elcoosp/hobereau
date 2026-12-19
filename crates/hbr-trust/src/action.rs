//! The declared-mode script action (HM-52 A2: "A declared-IO script in
//! declared mode is cached by its declared inputs and its outputs
//! replayed from CAS").
//!
//! The action is keyed by the HM-09 TLV preimage over `Domain::Script`:
//! the tool fingerprint (the interpreter's probed digest), the declared
//! input digests, the env whitelist, the script digest and the sandbox
//! profile digest. A hit replays the recorded [`OutputManifest`] through
//! the [`CasStore`] and never runs the script; a miss runs the script
//! through the [`hbr_exec::ToolDriver`] seam (sandbox-wrapped on macOS,
//! unwrapped on the Linux T2 lane — ADR-0021 §3), records the outputs'
//! digests into the manifest and fills the action cache. `alwaysOutOfDate`
//! phases skip both halves: they always run and never cache.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_cas::{ActionCache, ActionKey, CasStore, Domain, KeyBuilder, OutputManifest};
use hbr_exec::ToolDriver;
use hbr_fs::{Digest, PathToken};

use crate::error::{TrustError, TrustResult};
use crate::profile::SandboxPolicy;
use crate::trust_store::TrustStore;
use crate::violation::{scan_stderr, violation_detail};

/// One declared-mode script invocation: the typed input the executor
/// builds from a trusted-or-declared record. Everything the cache keys on
/// is here; the script body rides the child argv verbatim.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptSpec {
    /// The record's name (diagnostics only; never keyed).
    pub name: Option<String>,
    /// The verbatim script body.
    pub script: String,
    /// The declared input paths, repo-relative to `root`.
    pub declared_inputs: Vec<String>,
    /// The declared output paths, repo-relative to `root`.
    pub declared_outputs: Vec<String>,
    /// The scrubbed environment whitelist the child receives, exactly
    /// (§6: the driver never merges the parent environment).
    pub env: BTreeMap<String, String>,
    /// The interpreter argv before the script body
    /// (`["/bin/sh", "-c"]`).
    pub tool_argv: Vec<String>,
    /// The probed tool fingerprint (the interpreter's content digest). A
    /// script action is keyed by tool fingerprints, so an interpreter swap
    /// re-runs every script.
    pub tool_fingerprint: String,
    /// `alwaysOutOfDate`: run every time, consult and fill nothing
    /// (HM-52 scope: "alwaysOutOfDate never cached").
    pub always_out_of_date: bool,
}

impl ScriptSpec {
    /// The record label diagnostics carry.
    #[must_use]
    pub fn label(&self) -> String {
        crate::decision::phase_label(self.name.as_deref())
    }

    /// The script digest the trust store and the action key share
    /// (domain-separated BLAKE3 over the verbatim body).
    #[must_use]
    pub fn script_digest(&self) -> Digest {
        TrustStore::script_digest(&self.script)
    }
}

/// The outcome of one declared-mode script action.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScriptOutcome {
    /// Whether the outputs were replayed from CAS (`true`: the script did
    /// not run — the invocation-counter test pins this).
    pub from_cache: bool,
    /// The action key the action ran under (`None` for `alwaysOutOfDate`
    /// runs, which never key).
    pub key: Option<ActionKey>,
    /// The recorded (or replayed) output manifest.
    pub manifest: OutputManifest,
    /// The child's exit status (`0` for replayed hits).
    pub exit: i32,
}

/// Runs one declared-mode script action against `root` (the worktree the
/// declared paths resolve under; also the child's cwd), consulting
/// `cache` first and filling it on a miss. `policy` must be the
/// [`SandboxPolicy`] a declared decision produced
/// ([`crate::decision::ScriptExecution::Declared`]).
///
/// # Errors
///
/// [`TrustError::ScriptInputUnreadable`] (`HBR-2808`) when a declared
/// input cannot be hashed (before any consult — a missing input is never
/// cached as if present), [`TrustError::ScriptFailed`] (`HBR-2803`) on a
/// failed run, [`TrustError::ScriptViolation`] (`HBR-2802`) when the
/// failure carries a recognizable sandbox violation,
/// [`TrustError::ScriptReplayFailed`] (`HBR-2804`) when a cache hit
/// cannot be replayed, and [`TrustError::ProfileRefused`] (`HBR-2806`)
/// when a declared output never materialized.
pub fn run_declared(
    spec: &ScriptSpec,
    policy: &SandboxPolicy,
    root: &Path,
    driver: &dyn ToolDriver,
    cas: &CasStore,
    cache: &ActionCache,
) -> TrustResult<ScriptOutcome> {
    let label = spec.label();

    // The declared input digests first: a missing input refuses before any
    // consult, so a broken phase is never cached as if its inputs existed.
    let inputs = declared_input_digests(spec, root, &label)?;

    if !spec.always_out_of_date {
        let key = action_key(spec, policy, root, &inputs);
        let manifest = cache
            .get(&key)
            .map_err(|error| TrustError::ScriptReplayFailed {
                detail: error.to_string(),
            })?;
        if let Some(manifest) = manifest {
            manifest
                .replay(cas, root)
                .map_err(|error| TrustError::ScriptReplayFailed {
                    detail: error.to_string(),
                })?;
            return Ok(ScriptOutcome {
                from_cache: true,
                key: Some(key),
                manifest,
                exit: 0,
            });
        }
    }

    let response = run_child(spec, policy, root, driver, &label)?;
    if response.exit != 0 {
        return Err(child_failure(&label, &response));
    }

    // Record the declared outputs: hash what landed, put the content into
    // the store and fill the action cache (skipped entirely for
    // alwaysOutOfDate — always run, never cached).
    let manifest = record_outputs(spec, root, &label, cas)?;
    if !spec.always_out_of_date {
        let key = action_key(spec, policy, root, &inputs);
        cache
            .put(&key, &manifest)
            .map_err(|error| TrustError::ScriptReplayFailed {
                detail: error.to_string(),
            })?;
        return Ok(ScriptOutcome {
            from_cache: false,
            key: Some(key),
            manifest,
            exit: response.exit,
        });
    }

    Ok(ScriptOutcome {
        from_cache: false,
        key: None,
        manifest,
        exit: response.exit,
    })
}

/// Hashes every declared input into its hermetic token (refusing before
/// any consult — HBR-2808 for unreadable inputs, HBR-2806 for tokens that
/// are not hermetic).
fn declared_input_digests(
    spec: &ScriptSpec,
    root: &Path,
    label: &str,
) -> TrustResult<Vec<(PathToken, Digest)>> {
    let mut inputs = Vec::new();
    for input in &spec.declared_inputs {
        let token = PathToken::new(input).map_err(|error| TrustError::ProfileRefused {
            detail: format!("declared input {input:?} is not a hermetic token: {error}"),
        })?;
        let digest = Digest::of_file(&root.join(input)).map_err(|error| {
            TrustError::ScriptInputUnreadable {
                path: input.clone(),
                phase: label.to_owned(),
                detail: error.to_string(),
            }
        })?;
        inputs.push((token, digest));
    }
    Ok(inputs)
}

/// Builds the child request (interpreter + script body, sandbox-wrapped
/// where the platform applies the profile — ADR-0021 §4; the Linux T2 lane
/// runs the argv unwrapped) and drives it through the seam.
fn run_child(
    spec: &ScriptSpec,
    policy: &SandboxPolicy,
    root: &Path,
    driver: &dyn ToolDriver,
    label: &str,
) -> TrustResult<hbr_exec::ToolResponse> {
    let mut argv = spec.tool_argv.clone();
    argv.push(spec.script.clone());
    let argv = policy.wrap_argv(&argv, root);

    let mut request = hbr_exec::ToolRequest::new(
        &argv.iter().map(String::as_str).collect::<Vec<_>>(),
        root,
        "script",
    );
    request.env = spec.env.clone();
    driver
        .run(&request)
        .map_err(|diagnostic| TrustError::ScriptFailed {
            phase: label.to_owned(),
            exit: -1,
            detail: diagnostic.message().to_owned(),
        })
}

/// Maps a failed child into the typed violation/failed diagnostics: a
/// recognizable sandbox refusal is `HBR-2802` (denied path where
/// obtainable), anything else is `HBR-2803` with the stderr tail.
fn child_failure(label: &str, response: &hbr_exec::ToolResponse) -> TrustError {
    if let Some(violation) = scan_stderr(&response.stderr) {
        return TrustError::ScriptViolation {
            phase: label.to_owned(),
            detail: violation_detail(&violation),
        };
    }
    let stderr_tail = String::from_utf8_lossy(&response.stderr);
    TrustError::ScriptFailed {
        phase: label.to_owned(),
        exit: response.exit,
        detail: stderr_tail
            .lines()
            .next_back()
            .unwrap_or("no stderr captured")
            .to_owned(),
    }
}

/// Hashes the declared outputs that landed, puts their content into the
/// store and assembles the manifest (`HBR-2806` when an output never
/// materialized — an honest refusal, never an invented entry).
fn record_outputs(
    spec: &ScriptSpec,
    root: &Path,
    label: &str,
    cas: &CasStore,
) -> TrustResult<OutputManifest> {
    let mut manifest = OutputManifest::new();
    for output in &spec.declared_outputs {
        let path = root.join(output);
        let digest = Digest::of_file(&path).map_err(|error| TrustError::ProfileRefused {
            detail: format!("declared output {output:?} of {label} never materialized: {error}"),
        })?;
        let bytes = std::fs::read(&path).map_err(|error| TrustError::ProfileRefused {
            detail: format!("declared output {output:?} is unreadable: {error}"),
        })?;
        cas.put_content(&bytes)
            .map_err(|error| TrustError::ScriptReplayFailed {
                detail: error.to_string(),
            })?;
        // The recorded mode: the file's permission bits on unix, the
        // manifest default elsewhere (T2 goldens run on both).
        #[cfg(unix)]
        let mode = {
            use std::os::unix::fs::PermissionsExt;
            std::fs::symlink_metadata(&path).map_or(0o644, |meta| meta.permissions().mode() & 0o777)
        };
        #[cfg(not(unix))]
        let mode = 0o644;
        manifest.push(hbr_cas::ManifestEntry {
            path: output.clone(),
            digest,
            mode,
        });
    }
    Ok(manifest)
}

/// The `Domain::Script` preimage (HM-52 scope: "Script action keyed by
/// script digest, declared input digests, env whitelist and tool
/// fingerprints"). The sandbox profile digest rides as a setting so the
/// key explains which sandbox contract produced the outputs.
fn action_key(
    spec: &ScriptSpec,
    policy: &SandboxPolicy,
    root: &Path,
    inputs: &[(PathToken, Digest)],
) -> ActionKey {
    let mut builder = KeyBuilder::new(Domain::Script)
        .toolchain_fingerprint(spec.tool_fingerprint.clone())
        .setting("script.digest", spec.script_digest().to_hex())
        .setting("sandbox.profile", policy.profile_digest(root).to_hex());
    for (token, digest) in inputs {
        builder = builder.input(token.clone(), *digest);
    }
    for (key, value) in &spec.env {
        builder = builder.setting(format!("env.{key}"), value.clone());
    }
    builder.build().key()
}
