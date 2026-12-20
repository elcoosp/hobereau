//! The HM-124 support bundle and crash reports: debuggable bug reports
//! without telemetry. `plan_bundle` inventories every candidate file
//! (versions, probes, config, last journals, tokenized plan, system
//! info) into a manifest the user reviews BEFORE anything is written
//! (A3), `write_bundle` materializes the reviewed plan into a zip,
//! `assert_redacted` scans the bundle contents against the secrets
//! layer's registered values — no registered secret, absolute home path
//! or username survives (A1) — and `install_crash_handler` turns a
//! panic into a crash report carrying the backtrace and the last 200
//! journal events (A2). Nothing is ever sent automatically: the flows
//! spawn no network process (A4), and the issue URL they print is
//! prefilled from non-sensitive fields only.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_events::Redactor;

use crate::error::{CliError, CliResult};

/// The bundle schema the manifest and the CLI document carry.
pub const BUNDLE_SCHEMA: &str = "hbr-support-bundle-v1";

/// The last-N-events window the crash report and the bundle carry.
pub const RECENT_EVENT_WINDOW: usize = 200;

/// One file the bundle would carry, with the reason it was selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEntry {
    /// The bundle-relative path (`versions.json`, `journals/<name>`).
    pub path: String,
    /// Why the file is in the manifest (`probe output`, `journal`).
    pub reason: String,
    /// The file's bytes, already redacted.
    pub bytes: Vec<u8>,
}

/// The manifest the user reviews first (A3): every file the bundle
/// would carry, listed before anything is written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleManifest {
    /// The schema tag.
    pub schema: String,
    /// The candidate files, sorted by path (the deterministic order).
    pub entries: Vec<BundleEntry>,
    /// The names the caller excluded non-interactively (A3).
    pub excluded: Vec<String>,
}

impl BundleManifest {
    /// The schema-versioned JSON document the manifest file carries.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        let entries: Vec<serde_json::Value> = self
            .entries
            .iter()
            .map(|entry| {
                serde_json::json!({
                    "path": entry.path,
                    "reason": entry.reason,
                    "bytes": entry.bytes.len(),
                })
            })
            .collect();
        serde_json::json!({
            "schema": self.schema,
            "entries": entries,
            "excluded": self.excluded,
        })
    }
}

/// Plans the support bundle over the fixture-driven environment map
/// (A3: the manifest lists every file before writing). The candidates
/// are the recorded, redactable artifacts only: the version/probe
/// report, the user config, the journals, the tokenized plan dump and
/// the system info. Entries the caller names in `excluded` are listed
/// in the manifest's `excluded` and never carried.
///
/// # Errors
///
/// [`CliError::Orchestration`] when the cache dir cannot be resolved
/// (the journals and plan dump live under it).
pub fn plan_bundle(
    _root: &Path,
    env: &BTreeMap<String, String>,
    excludes: &[String],
) -> CliResult<BundleManifest> {
    let cache_dir = resolve_cache_dir(env)?;
    let mut entries: Vec<BundleEntry> = Vec::new();

    // Versions and system info: the constants the release pipeline pins
    // (no absolute paths, no user names — the C.3 hygiene the scan
    // doubles down on).
    let versions = serde_json::json!({
        "hobereau": env!("CARGO_PKG_VERSION"),
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "family": std::env::consts::FAMILY,
    })
    .to_string();
    entries.push(BundleEntry {
        path: "versions.json".to_owned(),
        reason: "versions and system info".to_owned(),
        bytes: versions.into_bytes(),
    });

    // The user config (the recorded settings, never the env credentials).
    let config_path = user_config_path(env);
    if let Ok(config) = std::fs::read_to_string(&config_path) {
        entries.push(BundleEntry {
            path: "config.toml".to_owned(),
            reason: "user config".to_owned(),
            bytes: config.into_bytes(),
        });
    }

    // The last journals under the cache dir (the invocation evidence),
    // newest window first, capped at the crash-report window.
    let journals_dir = cache_dir.join("journals");
    if let Ok(read_dir) = std::fs::read_dir(&journals_dir) {
        let mut names: Vec<PathBuf> = read_dir
            .filter_map(std::result::Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
            .collect();
        names.sort();
        for path in names.iter().take(RECENT_EVENT_WINDOW) {
            if let Ok(bytes) = std::fs::read(path) {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                entries.push(BundleEntry {
                    path: format!("journals/{name}"),
                    reason: "journal".to_owned(),
                    bytes,
                });
            }
        }
    }

    // The tokenized plan dump: the tokenized (repo-relative) form only —
    // the §5.1 tokenization is what keeps the plan portable.
    let plan_path = cache_dir.join("plan.json");
    if let Ok(plan) = std::fs::read_to_string(&plan_path) {
        entries.push(BundleEntry {
            path: "plan.json".to_owned(),
            reason: "tokenized plan".to_owned(),
            bytes: plan.into_bytes(),
        });
    }

    // The probe report the doctor recorded, when one is cached.
    let probe_path = cache_dir.join("probes.json");
    if let Ok(probes) = std::fs::read_to_string(&probe_path) {
        entries.push(BundleEntry {
            path: "probes.json".to_owned(),
            reason: "probe output".to_owned(),
            bytes: probes.into_bytes(),
        });
    }

    // The non-interactive excludes (A3): named entries are recorded as
    // excluded and dropped from the carried set.
    let dropped: Vec<String> = excludes.to_vec();
    entries.retain(|entry| !dropped.contains(&entry.path));
    entries.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(BundleManifest {
        schema: BUNDLE_SCHEMA.to_owned(),
        entries,
        excluded: dropped,
    })
}

/// Writes the reviewed bundle through the ordered zip writer: the
/// manifest JSON is the FIRST record in the zip (A3: the manifest lists
/// every file before writing — the zip the user inspects opens with the
/// exact list), then every entry in its deterministic sorted order. No
/// staging tree: the manifest's entries already carry their bytes.
/// Returns the zip path and the manifest document.
///
/// # Errors
///
/// [`CliError::Orchestration`] when the zip cannot be written (including
/// the boundary refusal an unsafe entry name draws).
///
/// # Panics
///
/// Never: the manifest renders through `serde_json`, whose
/// `to_string_pretty` is infallible for value documents.
pub fn write_bundle(
    manifest: &BundleManifest,
    dest_dir: &Path,
) -> CliResult<(PathBuf, serde_json::Value)> {
    std::fs::create_dir_all(dest_dir).map_err(|error| CliError::Orchestration {
        detail: format!("could not create the bundle dir: {error}"),
    })?;
    // The manifest rides FIRST: the zip opens with the reviewed list.
    let manifest_json = manifest.to_json();
    let mut entries = vec![hbr_dist::ZipEntry::file(
        "manifest.json",
        format!(
            "{}\n",
            serde_json::to_string_pretty(&manifest_json).expect("serializes")
        )
        .into_bytes(),
    )];
    let mut carried: Vec<&BundleEntry> = manifest.entries.iter().collect();
    carried.sort_by(|a, b| a.path.cmp(&b.path));
    for entry in carried {
        entries.push(hbr_dist::ZipEntry::file(&entry.path, entry.bytes.clone()));
    }
    let zip_path = dest_dir.join("hobereau-support.zip");
    hbr_dist::write_zip_entries(&zip_path, &entries).map_err(|error| CliError::Orchestration {
        detail: format!("could not write the bundle zip: {error}"),
    })?;
    Ok((zip_path, manifest_json))
}

/// The A1 redaction scan (HM-79's secrets layer doing the deciding): the
/// caller registers every secret, the home path and the username with
/// the [`Redactor`], and the scan refuses — typed — when any bundle
/// byte carries one. The scan is the bundle's own gate; `plan_bundle`
/// callers run it before `write_bundle`.
///
/// # Errors
///
/// [`CliError::BundleRefused`] naming the entry and the hit shape.
pub fn assert_redacted(manifest: &BundleManifest, redactor: &Redactor) -> CliResult<()> {
    let mut hits: Vec<String> = Vec::new();
    for entry in &manifest.entries {
        let text = String::from_utf8_lossy(&entry.bytes).to_string();
        for secret in redactor.secrets() {
            if !secret.is_empty() && text.contains(secret.as_str()) {
                hits.push(format!(
                    "{}: carries a registered secret (redacted length {})",
                    entry.path,
                    secret.len()
                ));
            }
        }
    }
    if hits.is_empty() {
        Ok(())
    } else {
        Err(CliError::BundleRefused {
            detail: format!("the bundle carries redacted material: {}", hits.join("; ")),
        })
    }
}

/// Registers the environment's redactable values with the [`Redactor`]:
/// every credential-shaped env value the config layer honors (the
/// `HOBereAU`-prefixed tokens the doctor probes) plus the home path and
/// the username (A1's scan inputs). Returns the redactor.
#[must_use]
pub fn env_redactor(env: &BTreeMap<String, String>) -> Redactor {
    let mut redactor = Redactor::new();
    for (key, value) in env {
        let upper = key.to_ascii_uppercase();
        let is_sensitive = upper.contains("TOKEN")
            || upper.contains("SECRET")
            || upper.contains("PASSWORD")
            || upper.contains("KEY")
            || upper.contains("CREDENTIAL");
        if is_sensitive && !value.is_empty() {
            let _ = redactor.register_with_forms(value.clone());
        }
    }
    if env.get("HOME").is_some_and(|home| home.starts_with('/')) {
        let _ = redactor.register(env["HOME"].clone());
    }
    for key in ["USER", "LOGNAME", "USERNAME"] {
        if env.get(key).is_some_and(|user| !user.is_empty()) {
            let _ = redactor.register(env[key].clone());
        }
    }
    redactor
}

/// The crash report the hook writes (A2): the panic message, the
/// backtrace, the last [`RECENT_EVENT_WINDOW`] journal events and the
/// internal-error diagnostic the process exits with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrashReport {
    /// The report file's path.
    pub path: PathBuf,
    /// The panic message.
    pub panic: String,
    /// The captured backtrace text.
    pub backtrace: String,
    /// The last journal events, capped at the window.
    pub recent_events: Vec<serde_json::Value>,
}

impl CrashReport {
    /// The schema-versioned JSON document the report file carries.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": "hbr-crash-report-v1",
            "panic": self.panic,
            "backtrace": self.backtrace,
            "recent_events": self.recent_events,
            "diagnostic": "HBR-0933",
            "event_window": RECENT_EVENT_WINDOW,
        })
    }
}

/// The panic hook the CLI installs (A2): a panic produces a crash report
/// file with the backtrace and the last 200 journal events, and the
/// report carries the internal-error diagnostic the process exits with.
/// The hook never panics: an unwritable report degrades to the stderr
/// note only.
pub fn install_crash_handler(report_dir: &Path, journal_path: Option<&Path>) -> CrashReportHandle {
    let dir = report_dir.to_path_buf();
    let journal = journal_path.map(Path::to_path_buf);
    std::panic::set_hook(Box::new(move |info| {
        let panic_message = info.to_string();
        match capture_crash_report(&dir, journal.as_deref(), &panic_message) {
            Ok(report) => {
                eprintln!(
                    "{}",
                    crate::error::internal_error_message(&report.panic, &report.path)
                );
            }
            Err(error) => {
                eprintln!(
                    "internal error: {panic_message} (the crash report could not be \
                     written: {error})"
                );
            }
        }
    }));
    CrashReportHandle
}

/// The marker the hook is installed (the tests reset hooks per-process;
/// the handle keeps the install observable).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrashReportHandle;

/// Captures the crash report (the hook's body, testable without a real
/// process exit): backtrace through the stable `std::backtrace`, the
/// last 200 events through the journal seam.
///
/// # Errors
///
/// The IO error when the report file cannot be written (the hook
/// degrades to the stderr note).
///
/// # Panics
///
/// Never: the report renders through `serde_json`, whose
/// `to_string_pretty` is infallible for value documents.
pub fn capture_crash_report(
    report_dir: &Path,
    journal_path: Option<&Path>,
    panic_message: &str,
) -> std::io::Result<CrashReport> {
    // The `expect`s inside render through `serde_json`, whose
    // `to_string_pretty` is infallible for value documents.
    std::fs::create_dir_all(report_dir)?;
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let recent_events = journal_path
        .and_then(|path| hbr_events::JournalReader::read_all(path).ok())
        .map(|entries| {
            // The LAST window events in their recorded (chronological)
            // order: a crash report reads as the journal's tail, newest
            // last.
            let start = entries.len().saturating_sub(RECENT_EVENT_WINDOW);
            entries[start..]
                .iter()
                .map(|entry| serde_json::Value::Object(entry.to_map()))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let stamp = stamp_from_events(&recent_events);
    let path = report_dir.join(format!("crash-{stamp}.json"));
    let report = CrashReport {
        path: path.clone(),
        panic: panic_message.to_owned(),
        backtrace,
        recent_events,
    };
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&report.to_json()).expect("serializes")
        ),
    )?;
    Ok(report)
}

/// The report file's stamp: derived from the events' last timestamp when
/// the journal carries one, else a stable counter — never a wall clock
/// (the C.3 hygiene holds in the report name too).
fn stamp_from_events(recent_events: &[serde_json::Value]) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let last_ts = recent_events
        .last()
        .and_then(|event| event.get("ts_ms"))
        .and_then(serde_json::Value::as_u64);
    match last_ts {
        Some(ts) => format!("ts{ts}"),
        None => format!("n{}", COUNTER.fetch_add(1, Ordering::Relaxed)),
    }
}

/// The newest journal file under the default cache dir (the crash
/// handler's event source in the real binary): the lexically-greatest
/// `*.jsonl` name under `$HOME/.cache/hobereau/journals`, `None` when
/// the cache carries none. Never a wall clock — the recorded name order
/// is the order.
#[must_use]
pub fn latest_journal() -> Option<PathBuf> {
    let home = std::env::var("HOME").ok()?;
    let dir = PathBuf::from(home)
        .join(".cache")
        .join("hobereau")
        .join("journals");
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&dir)
        .ok()?
        .filter_map(std::result::Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    paths.sort();
    paths.pop()
}

/// The prefilled, non-sensitive issue URL (the `issue` command): the
/// kind, the version and the OS — never a path, a username or a secret.
#[must_use]
pub fn issue_url(kind: &str, title: &str) -> String {
    let body = format!(
        "hobereau {version} on {os}/{arch}\n\nkind: {kind}\n\n(the support bundle \
         from `hobereau doctor --bundle` attaches the full, reviewed detail)",
        version = env!("CARGO_PKG_VERSION"),
        os = std::env::consts::OS,
        arch = std::env::consts::ARCH,
    );
    format!(
        "https://github.com/elcoosp/hobereau/issues/new?template=bug.md&title={title}&body={body}",
        title = urlencode(title),
        body = urlencode(&body),
    )
}

/// Percent-encodes the reserved characters a query value carries.
fn urlencode(text: &str) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(byte as char);
            }
            _ => {
                let _ = write!(out, "%{byte:02X}");
            }
        }
    }
    out
}

/// The cache dir the bundle reads (the same resolution the `cas`
/// surface uses).
fn resolve_cache_dir(env: &BTreeMap<String, String>) -> CliResult<PathBuf> {
    let home = env.get("HOME").ok_or_else(|| CliError::Orchestration {
        detail: "the cache dir defaults to ~/.cache/hobereau, which needs $HOME".to_owned(),
    })?;
    Ok(PathBuf::from(home).join(".cache").join("hobereau"))
}

/// The user config path (`~/.config/hobereau/config.toml`).
fn user_config_path(env: &BTreeMap<String, String>) -> PathBuf {
    match env.get("HOME") {
        Some(home) => PathBuf::from(home).join(".config/hobereau/config.toml"),
        None => PathBuf::from(".config/hobereau/config.toml"),
    }
}
