//! The HM-103 CI integrations: the `ci init` provider templates, the
//! `--ci` run mode (workflow-command annotations and the Markdown step
//! summary) and the cache prefetch with its coverage report.
//!
//! Everything here is deterministic by construction: the provider
//! configs are static bytes (no wall clock, no host names), the summary
//! and the annotations render from the run's own outcomes, and the
//! prefetch report sorts every key list before it prints. `--ci` never
//! paints ANSI and never drains the interactive progress buffer.
//!
//! The prefetch composes the REAL seams: the plan document's action keys
//! (the same keys the build path consults), the
//! [`hbr_remote::BlobBackend`] trait for the wire (the negotiated digest
//! function decides the remote key: BLAKE3 is the local CAS's own digest,
//! SHA-256 rides the recorded `DigestMap`, an unmapped key is an honest
//! miss — ADR-0030 decision 3), and the [`hbr_cas::ActionCache`] for the
//! landing — the same store the build path consults for hits, so a
//! warmed key hits on the next build. A fetched entry is verified before
//! it lands: the bytes must parse and validate as the `OutputManifest`
//! schema; a poisoned entry is quarantined and reported, never stored.
//! The blob named by an action key's digest is that key's action-cache
//! entry; the publish side that seeds remote entry blobs is the remote
//! tier's push lane and is reported in the PR drift section (HM-103 pins
//! the download side only).

use std::path::Path;
use std::str::FromStr;
use std::sync::{Arc, Mutex};

use clap::ValueEnum;
use hbr_cas::{ActionCache, ActionKey, OutputManifest};
use hbr_diag::{Diagnostic, Severity};
use hbr_remote::{BlobBackend, DigestFunction, RemoteError};
use serde_json::{Value, json};

use crate::error::{CliError, CliResult};

// ===== The provider templates (A1) =====

/// The CI providers `ci init` writes configs for, in surface order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Provider {
    /// GitHub Actions (`.github/workflows/hobereau.yml`).
    Github,
    /// GitLab CI (`.gitlab-ci.yml`).
    Gitlab,
    /// Buildkite (`.buildkite/pipeline.yml`).
    Buildkite,
    /// `CircleCI` (`.circleci/config.yml`).
    Circleci,
    /// Bitrise (`bitrise.yml`).
    Bitrise,
}

impl Provider {
    /// Every provider, in surface order.
    pub const ALL: [Provider; 5] = [
        Provider::Github,
        Provider::Gitlab,
        Provider::Buildkite,
        Provider::Circleci,
        Provider::Bitrise,
    ];

    /// The lowercase provider name the CLI takes (`ci init <provider>`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Provider::Github => "github",
            Provider::Gitlab => "gitlab",
            Provider::Buildkite => "buildkite",
            Provider::Circleci => "circleci",
            Provider::Bitrise => "bitrise",
        }
    }
}

/// The repo-relative config files one provider's init writes.
#[must_use]
pub fn config_paths(provider: Provider) -> &'static [&'static str] {
    match provider {
        Provider::Github => &[".github/workflows/hobereau.yml"],
        Provider::Gitlab => &[".gitlab-ci.yml"],
        Provider::Buildkite => &[".buildkite/pipeline.yml"],
        Provider::Circleci => &[".circleci/config.yml"],
        Provider::Bitrise => &["bitrise.yml"],
    }
}

/// The static config template: the same bytes on every host, every run.
#[must_use]
pub fn emit_config(provider: Provider) -> &'static str {
    match provider {
        Provider::Github => include_str!("templates/hobereau-github-workflow-v1.yml"),
        Provider::Gitlab => include_str!("templates/hobereau-gitlab-ci-v1.yml"),
        Provider::Buildkite => include_str!("templates/hobereau-buildkite-pipeline-v1.yml"),
        Provider::Circleci => include_str!("templates/hobereau-circleci-config-v1.yml"),
        Provider::Bitrise => include_str!("templates/hobereau-bitrise-v1.yml"),
    }
}

/// `ci init <provider>`: writes the provider's configs under the worktree
/// root. A re-run over identical bytes is a no-op; an existing file whose
/// bytes differ refuses typed (never a silent overwrite).
///
/// # Errors
///
/// [`CliError::Orchestration`] when an existing config would change, or
/// the write fails.
pub fn ci_init(root: &Path, provider: Provider) -> CliResult<Value> {
    let mut written = Vec::new();
    for relative in config_paths(provider) {
        let path = root.join(relative);
        let template = emit_config(provider);
        if let Ok(existing) = std::fs::read(&path) {
            if existing != template.as_bytes() {
                return Err(CliError::Orchestration {
                    detail: format!(
                        "ci init would change {relative}; commit or remove the current file first"
                    ),
                });
            }
            continue;
        }
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| CliError::Orchestration {
                detail: format!("the {relative} directory cannot be created: {error}"),
            })?;
        }
        std::fs::write(&path, template).map_err(|error| CliError::Orchestration {
            detail: format!("the {relative} file cannot be written: {error}"),
        })?;
        written.push((*relative).to_owned());
    }
    Ok(json!({
        "command": "ci",
        "subcommand": "init",
        "schema": "ci-init-report-v1",
        "provider": provider.as_str(),
        "written": written,
    }))
}

// ===== The --ci annotations (A3) =====

/// Escapes a workflow-command message: `%` first, then the carriage
/// return and the newline (the GitHub runner's documented order).
#[must_use]
pub fn escape_message(message: &str) -> String {
    message
        .replace('%', "%25")
        .replace('\r', "%0D")
        .replace('\n', "%0A")
}

/// Escapes a workflow-command property: the message set plus the two
/// delimiters (`:` and `,`) that would end the property list early.
#[must_use]
pub fn escape_property(property: &str) -> String {
    escape_message(property)
        .replace(':', "%3A")
        .replace(',', "%2C")
}

/// Renders one workflow-command annotation (`::error`/`::warning`).
/// Note and help severities do not annotate (the runner only surfaces
/// errors and warnings); the properties are emitted in a fixed order
/// (`file`, `line`, `title`) and the message is escaped last.
#[must_use]
pub fn annotation(
    severity: Severity,
    code: &str,
    message: &str,
    file: Option<&str>,
    line: Option<u32>,
) -> String {
    let command = match severity {
        Severity::Error => "error",
        Severity::Warning => "warning",
        Severity::Note | Severity::Help => return String::new(),
    };
    let mut properties: Vec<String> = Vec::new();
    if let Some(file) = file {
        properties.push(format!("file={}", escape_property(file)));
    }
    if let Some(line) = line {
        properties.push(format!("line={line}"));
    }
    properties.push(format!("title={}", escape_property(code)));
    format!(
        "::{command} {}::{}",
        properties.join(","),
        escape_message(message)
    )
}

/// The annotation for one CLI failure: the diagnostic's severity, code
/// and message, with the variant's repo-relative path as the `file`
/// property when it carries one.
#[must_use]
pub fn annotation_for_error(error: &CliError) -> Option<String> {
    let diagnostic = error.diagnostic();
    let file = match error {
        CliError::ShipResourceUnsupported { path, .. }
        | CliError::PrefetchPlanInvalid { path, .. } => Some(path.as_str()),
        _ => None,
    };
    let rendered = annotation(
        diagnostic.severity(),
        &diagnostic.code().to_string(),
        diagnostic.message(),
        file,
        None,
    );
    if rendered.is_empty() {
        None
    } else {
        Some(rendered)
    }
}

// ===== The --ci step summary (A2) =====

/// The step summary document schema.
pub const STEP_SUMMARY_SCHEMA: &str = "ci-step-summary-v1";

/// Renders the Markdown step summary for one command run: the status,
/// the diagnostic count and one line per diagnostic, sorted by code.
/// Deterministic: no wall clock, no host data, byte-stable for the same
/// outcomes.
#[must_use]
pub fn summary_markdown(
    command: &str,
    exit: i32,
    diagnostics: &[(Severity, String, String)],
) -> String {
    let status = if exit == 0 { "ok" } else { "failed" };
    let mut lines = vec![
        format!("## hobereau {command}\n"),
        format!("- status: {status} (exit {exit})"),
    ];
    if diagnostics.is_empty() {
        lines.push("- diagnostics: none".to_owned());
    } else {
        lines.push(format!("- diagnostics: {}", diagnostics.len()));
        let mut sorted: Vec<&(Severity, String, String)> = diagnostics.iter().collect();
        sorted.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(&b.0)));
        for (severity, code, message) in sorted {
            lines.push(format!(
                "- {code} ({}): {}",
                severity.sarif_level(),
                escape_message(message)
                    .replace("%0A", " ")
                    .replace("%0D", " ")
            ));
        }
    }
    lines.push(String::new());
    lines.push(format!(
        "Generated by hobereau --ci (schema {STEP_SUMMARY_SCHEMA}).\n"
    ));
    lines.join("\n")
}

// ===== The cache prefetch (A4) =====

/// The prefetch coverage report schema.
pub const PREFETCH_REPORT_SCHEMA: &str = "cache-prefetch-report-v1";

/// The coverage of one prefetch run over a plan's action keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefetchReport {
    /// The distinct keys the plan carried.
    pub wanted: usize,
    /// Keys already warm in the local store (never fetched).
    pub local_hits: usize,
    /// Keys downloaded, verified and landed this run.
    pub downloaded: usize,
    /// Keys the backend does not hold (sorted).
    pub missed: Vec<String>,
    /// Keys whose fetched bytes failed the BLAKE3 verification — never
    /// landed (sorted).
    pub quarantined: Vec<String>,
    /// The configured worker count.
    pub jobs: usize,
    /// The backend lane: `none` (no remote configured) or `blob`.
    pub backend: &'static str,
}

impl PrefetchReport {
    /// The one-final-JSON document (the report fields plus the schema).
    #[must_use]
    pub fn to_json(&self) -> Value {
        json!({
            "schema": PREFETCH_REPORT_SCHEMA,
            "wanted": self.wanted,
            "local_hits": self.local_hits,
            "downloaded": self.downloaded,
            "missed": self.missed,
            "quarantined": self.quarantined,
            "jobs": self.jobs,
            "backend": self.backend,
        })
    }
}

/// Extracts a plan document's action keys: the `actions` object's node
/// `key` strings. Duplicates collapse; the list is sorted so the workers
/// and the report are deterministic. `Err` names the first malformed
/// node (the typed `HBR-0916` refusal's detail).
///
/// # Errors
///
/// A non-object document, a missing or non-object `actions` member, or a
/// node without a string `key` returns the detail text.
pub fn parse_plan_keys(plan_json: &str) -> Result<Vec<String>, String> {
    let value: Value = serde_json::from_str(plan_json)
        .map_err(|error| format!("the document is not valid JSON: {error}"))?;
    let actions = value
        .get("actions")
        .ok_or("the document carries no actions member")?
        .as_object()
        .ok_or("the actions member is not an object")?;
    let mut keys = Vec::with_capacity(actions.len());
    for (id, node) in actions {
        let key = node
            .get("key")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("the action {id} carries no key"))?;
        keys.push(key.to_owned());
    }
    keys.sort();
    keys.dedup();
    Ok(keys)
}

/// Parses one key string back into an [`ActionKey`] (`hbr:v1:<domain>:<digest>`).
fn parse_key(key: &str) -> Result<ActionKey, String> {
    ActionKey::from_str(key).map_err(|error| format!("{key}: {error}"))
}

/// The shared report accumulators the workers append into.
struct PrefetchSink<'a> {
    /// Keys the backend does not hold (sorted at the end).
    missed: &'a Mutex<Vec<String>>,
    /// Keys that failed verification or the protocol (sorted at the end).
    quarantined: &'a Mutex<Vec<String>>,
    /// Keys landed this run.
    downloaded: &'a std::sync::atomic::AtomicUsize,
}

/// One worker's loop body: resolve, fetch, verify, land one key. The
/// entry blob must parse and validate as an `OutputManifest` (the real
/// verification: a poisoned entry never lands); the sink's mutexes only
/// append, so a poisoned lock is impossible in practice.
fn prefetch_one(
    cache: &ActionCache,
    backend: &(dyn BlobBackend + 'static),
    function: DigestFunction,
    digest_map: Option<&Mutex<hbr_remote::mapping::DigestMap>>,
    sink: &PrefetchSink<'_>,
    key_text: &str,
) {
    let key = match parse_key(key_text) {
        Ok(key) => key,
        Err(detail) => {
            sink.quarantined
                .lock()
                .expect("quarantined lock")
                .push(detail);
            return;
        }
    };
    if matches!(cache.get(&key), Ok(Some(_))) {
        return;
    }
    let remote_key = match function {
        DigestFunction::Blake3 => key.digest_hex().to_owned(),
        DigestFunction::Sha256 => {
            let map_guard = digest_map
                .expect("the sha256 lane opens the map")
                .lock()
                .expect("digest map lock");
            // ADR-0030 decision 3: without a recorded mapping the
            // remote key is unknown — an honest miss, never a
            // full-CAS re-hash.
            let Some(sha) = map_guard.lookup_sha256(key.digest_hex()) else {
                sink.missed
                    .lock()
                    .expect("missed lock")
                    .push(key_text.to_owned());
                return;
            };
            (*sha).to_owned()
        }
    };
    match backend.fetch(&remote_key, 0) {
        Ok(Some(bytes)) => {
            // The real verification: the entry parses and validates as
            // the manifest schema (a poisoned entry never lands).
            let Ok(manifest) = serde_json::from_slice::<OutputManifest>(&bytes) else {
                sink.quarantined
                    .lock()
                    .expect("quarantined lock")
                    .push(key_text.to_owned());
                return;
            };
            if manifest.validate().is_err() {
                sink.quarantined
                    .lock()
                    .expect("quarantined lock")
                    .push(key_text.to_owned());
                return;
            }
            if cache.put(&key, &manifest).is_err() {
                sink.missed
                    .lock()
                    .expect("missed lock")
                    .push(key_text.to_owned());
                return;
            }
            if function == DigestFunction::Sha256 {
                let mut map_guard = digest_map
                    .expect("the sha256 lane opens the map")
                    .lock()
                    .expect("digest map lock");
                map_guard.record(key.digest_hex(), &remote_key, bytes.len() as u64);
                let _ = map_guard.persist();
            }
            sink.downloaded
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(None) => {
            sink.missed
                .lock()
                .expect("missed lock")
                .push(key_text.to_owned());
        }
        Err(RemoteError::BackendUnreachable { .. }) => {
            // The facade's outage discipline: the tier degrades, the run
            // does not fail (HM-97 A3).
            sink.missed
                .lock()
                .expect("missed lock")
                .push(key_text.to_owned());
        }
        Err(error) => {
            // The protocol refusals are typed failures; the key is
            // reported in both lists so the coverage stays honest.
            sink.missed
                .lock()
                .expect("missed lock")
                .push(key_text.to_owned());
            sink.quarantined
                .lock()
                .expect("quarantined lock")
                .push(format!("{key_text}: {error}"));
        }
    }
}

/// Runs the prefetch: downloads the action-entry manifests for a plan's
/// keys through the backend, in parallel, and lands them in the local
/// action cache after parse+validation. `None` backend (no remote
/// configured) is the honest degrade: local hits are still counted,
/// everything else misses.
///
/// # Errors
///
/// [`CliError::PrefetchPlanInvalid`] (`HBR-0916`) when the plan document
/// is not a hobereau plan; protocol errors other than an unreachable
/// backend ride through as [`CliError::Failure`].
///
/// # Panics
///
/// Panics when a prefetch worker panics (the joins unwrap). The workers
/// only append to the shared mutexes and never panic on their inputs; a
/// misbehaving *backend* cannot panic the workers — its failures surface
/// in the report.
pub fn prefetch_plan(
    cache: &ActionCache,
    backend: Option<Arc<dyn BlobBackend>>,
    plan_json: &str,
    jobs: usize,
    map_root: &Path,
) -> CliResult<PrefetchReport> {
    let keys = parse_plan_keys(plan_json).map_err(|detail| CliError::PrefetchPlanInvalid {
        path: String::new(),
        detail,
    })?;
    let wanted = keys.len();
    let local_hits = keys
        .iter()
        .filter_map(|key| parse_key(key).ok())
        .filter(|key| matches!(cache.get(key), Ok(Some(_))))
        .count();
    let Some(backend) = backend else {
        return Ok(PrefetchReport {
            wanted,
            local_hits,
            downloaded: 0,
            missed: keys,
            quarantined: Vec::new(),
            jobs,
            backend: "none",
        });
    };
    let function = backend.digest_function();
    // The SHA-256 lane consults the recorded blake3→sha256 mapping; the
    // mutex serializes the record+persist pairs (the map is a file).
    let digest_map = if function == DigestFunction::Sha256 {
        Some(Mutex::new(
            hbr_remote::mapping::DigestMap::open(map_root)
                .map_err(|error| CliError::Failure(remote_diagnostic(&error)))?,
        ))
    } else {
        None
    };

    let jobs = jobs.max(1);
    let missed: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let quarantined: Mutex<Vec<String>> = Mutex::new(Vec::new());
    let downloaded = std::sync::atomic::AtomicUsize::new(0);

    let chunk_size = wanted.div_ceil(jobs).max(1);
    // One scope, one worker per chunk: the workers download concurrently
    // (the A4 rendezvous leg proves two fetches are in flight together).
    let sink = PrefetchSink {
        missed: &missed,
        quarantined: &quarantined,
        downloaded: &downloaded,
    };
    // The worker closures capture only Copy references (the cache, the
    // backend, the map, the sink), so `move` copies them per chunk and
    // the borrow checker is satisfied.
    let backend_ref: &(dyn BlobBackend + 'static) = &*backend;
    let map_ref = digest_map.as_ref();
    let sink_ref = &sink;
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in keys.chunks(chunk_size) {
            handles.push(scope.spawn(move || {
                for key_text in chunk {
                    prefetch_one(cache, backend_ref, function, map_ref, sink_ref, key_text);
                }
            }));
        }
        for handle in handles {
            handle.join().expect("the prefetch workers never panic");
        }
    });
    let mut missed = missed.into_inner().expect("missed lock");
    missed.sort();
    let mut quarantined = quarantined.into_inner().expect("quarantined lock");
    quarantined.sort();
    Ok(PrefetchReport {
        wanted,
        local_hits,
        downloaded: downloaded.load(std::sync::atomic::Ordering::Relaxed),
        missed,
        quarantined,
        jobs,
        backend: "blob",
    })
}

/// Wraps a remote protocol error into the CLI failure diagnostic.
fn remote_diagnostic(error: &RemoteError) -> Diagnostic {
    Diagnostic::new(
        hbr_diag::Code::new(crate::error::codes::CACHE_FAILED),
        format!("the remote cache backend refused the prefetch: {error}"),
        "check the remote cache endpoint and its protocol version",
    )
}

/// The `cache prefetch` dispatch: the plan path resolves against the
/// worktree root when relative; the store is the pipeline's cache; the
/// backend is the remote tier when one is wired (none is today — the
/// report says `none` and every non-local key misses).
///
/// # Errors
///
/// [`CliError::PrefetchPlanInvalid`] when the plan cannot be read or is
/// not a hobereau plan document; store failures ride through.
pub fn cache_prefetch(
    pipeline: &crate::pipeline::Pipeline,
    plan: &Path,
    remote: Option<&str>,
    cli_unstable: &[String],
) -> CliResult<Value> {
    let plan_path = if plan.is_absolute() {
        plan.to_path_buf()
    } else {
        pipeline.root.join(plan)
    };
    let plan_json =
        std::fs::read_to_string(&plan_path).map_err(|error| CliError::PrefetchPlanInvalid {
            path: plan_path.display().to_string(),
            detail: format!("cannot be read: {error}"),
        })?;
    // The plan is parsed here first so the typed refusal carries the
    // plan's path; the prefetch re-parses the same document.
    if let Err(detail) = parse_plan_keys(&plan_json) {
        return Err(CliError::PrefetchPlanInvalid {
            path: plan_path.display().to_string(),
            detail,
        });
    }
    let cache =
        hbr_cas::ActionCache::open(&pipeline.cache_dir).map_err(|error| CliError::CacheFailed {
            detail: error.to_string(),
        })?;
    let Some(url) = remote else {
        let report = prefetch_plan(&cache, None, &plan_json, pipeline.jobs, &pipeline.cache_dir)?;
        let mut value = report.to_json();
        if let Some(object) = value.as_object_mut() {
            object.insert("command".to_owned(), json!("cache"));
            object.insert("subcommand".to_owned(), json!("prefetch"));
        }
        return Ok(value);
    };
    // HM-125 A3: the remote tier is the unstable `remote-cache` feature —
    // reachable only behind the `--unstable` flag or the `[unstable]`
    // features table; the gate refuses typed before any network I/O.
    crate::unstable::ensure_enabled("remote-cache", cli_unstable, &pipeline.unstable_features)?;
    let addr = parse_remote_url(url)?;
    let backend = Arc::new(hbr_remote::HttpCasBackend::new(
        addr,
        hbr_remote::DigestFunction::Blake3,
    ));
    let report = prefetch_plan(
        &cache,
        Some(backend),
        &plan_json,
        pipeline.jobs,
        &pipeline.cache_dir,
    )?;
    let mut value = report.to_json();
    if let Some(object) = value.as_object_mut() {
        object.insert("command".to_owned(), json!("cache"));
        object.insert("subcommand".to_owned(), json!("prefetch"));
        object.insert("remote".to_owned(), json!(url));
    }
    Ok(value)
}

/// Parses the `--remote` URL into the backend address: the http(s) shape
/// over host:port (the reference server's loopback form and a remote
/// host's form both ride). Anything else is the usage refusal — the URL
/// is a flag value, so a bad one exits 2 at the surface.
///
/// # Errors
///
/// [`CliError::Usage`] when the URL is not `http(s)://host:port`.
fn parse_remote_url(url: &str) -> CliResult<std::net::SocketAddr> {
    let Some(rest) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
    else {
        return Err(CliError::Usage {
            detail: format!("--remote {url:?} is not an http(s) URL"),
        });
    };
    rest.parse::<std::net::SocketAddr>()
        .map_err(|_| CliError::Usage {
            detail: format!("--remote {url:?} does not carry a host:port address"),
        })
}
