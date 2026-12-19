//! The HM-32 release pipeline (`cargo xtask release`): the machinery that
//! stages `hobereau` release artifacts, writes the checksum manifest and
//! the `CycloneDX` SBOM, and proves the A1 byte-identity clause with a
//! double-build verdict.
//!
//! Every process spawn rides the [`hbr_exec`] seam (HM-07 A1): the
//! [`Runner`] alias is the one execution point, so the release build runs
//! through the [`hbr_exec::RealDriver`] locally and in CI while the T2
//! tests inject a scripted fake — the same shape the gates runner uses.
//! The matrix ([`RELEASE_TARGETS`]) is the scope's build matrix (macOS
//! `arm64`/`x86_64`, Linux `x86_64`/`aarch64`); CI realizes it in
//! `.github/workflows/release.yml`, the local `build` command realizes the
//! host entry.
//!
//! Release failures surface as verdicts, not registry codes: HM-32's front
//! matter allocates no diagnostic block, so only infrastructure errors
//! (unreadable files, a failed build command) map onto the existing
//! `xtask` codes — a non-reproducible rebuild is a [`RebuildVerdict`] the
//! caller turns into an exit code.

use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;
use std::path::{Path, PathBuf};

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::{XtaskError, XtaskResult, io_repo};

/// The process execution seam (HM-07 A1): anything the release pipeline
/// spawns goes through this closure, which is the [`hbr_exec::RealDriver`]
/// in production and a scripted fake in T2 tests.
pub type Runner<'a> = &'a mut dyn FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic>;

/// The checksum manifest name the release publishes and `install.sh`
/// verifies against (A3).
pub const CHECKSUMS_FILE: &str = "SHA256SUMS";

/// One release target of the A1 build matrix (HM-32 scope: macOS
/// `arm64`/`x86_64` and Linux `x86_64`/`aarch64`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    /// The Rust target triple.
    pub triple: &'static str,
    /// The OS family (`darwin` or `linux`).
    pub os: &'static str,
}

/// The pinned release matrix, in scope order (macOS first, then Linux).
/// `.github/workflows/release.yml` realizes exactly these four entries and
/// the HM-32 pin test asserts the parity.
pub const RELEASE_TARGETS: [Target; 4] = [
    Target {
        triple: "aarch64-apple-darwin",
        os: "darwin",
    },
    Target {
        triple: "x86_64-apple-darwin",
        os: "darwin",
    },
    Target {
        triple: "x86_64-unknown-linux-gnu",
        os: "linux",
    },
    Target {
        triple: "aarch64-unknown-linux-gnu",
        os: "linux",
    },
];

/// The release build parameters — the tag build CI runs once per matrix
/// target.
#[derive(Debug, Clone)]
pub struct BuildSpec {
    /// The release tag (`v0.1.0`); release builds run from a tag (A1).
    pub tag: String,
    /// The epoch pinned into every build (`SOURCE_DATE_EPOCH`), derived
    /// from the tag commit — never the wall clock.
    pub source_date_epoch: u64,
    /// The package the binary ships from.
    pub package: &'static str,
    /// The binary name.
    pub binary: &'static str,
}

/// One staged release artifact with its SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Artifact {
    /// The artifact file name in the release directory.
    pub name: String,
    /// The lowercase hex SHA-256 of the bytes.
    pub sha256: String,
    /// The byte size.
    pub bytes: u64,
}

/// The double-build verdict (A1's byte-identity clause): the same tag
/// built twice under the pinned environment must yield identical bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RebuildVerdict {
    /// `true` when the two builds' digests match.
    pub reproducible: bool,
    /// The two SHA-256 digests, first and second build.
    pub digests: [String; 2],
    /// The artifact names that differed (empty when reproducible).
    pub differing: Vec<String>,
}

/// The child environment for a release build: the process environment plus
/// the pinned reproducibility variables — `SOURCE_DATE_EPOCH`,
/// `CARGO_INCREMENTAL=0` and `RUSTFLAGS` remapping the build root to the
/// fixed `/hobereau` prefix (HM-32 scope: `--locked`; remapped paths;
/// `SOURCE_DATE_EPOCH`).
#[must_use]
pub fn build_environment(root: &Path, source_date_epoch: u64) -> BTreeMap<String, String> {
    let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut env: BTreeMap<String, String> = std::env::vars().collect();
    env.insert(
        String::from("SOURCE_DATE_EPOCH"),
        source_date_epoch.to_string(),
    );
    env.insert(String::from("CARGO_INCREMENTAL"), String::from("0"));
    env.insert(
        String::from("RUSTFLAGS"),
        format!("--remap-path-prefix={}=/hobereau", canonical.display()),
    );
    env
}

/// Runs one `cargo` command through the runner seam; a non-zero exit (or
/// unparseable output) is a [`XtaskError::ReleaseStep`].
fn run_cargo(
    step: &'static str,
    argv: &[String],
    root: &Path,
    env: &BTreeMap<String, String>,
    runner: Runner<'_>,
) -> XtaskResult<ToolResponse> {
    let request = ToolRequest::new(
        argv.iter()
            .map(String::as_str)
            .collect::<Vec<&str>>()
            .as_slice(),
        root,
        format!("release-{step}"),
    )
    .with_env(env.clone());
    let response = runner(&request).map_err(|diagnostic| XtaskError::ReleaseStep {
        step: step.to_owned(),
        exit: -1,
        detail: diagnostic.message().to_owned(),
    })?;
    if response.exit != 0 {
        // The step's stderr tail rides the error context — capped so a
        // chatty build cannot flood the diagnostic.
        let stderr = String::from_utf8_lossy(&response.stderr);
        let tail: String = stderr
            .chars()
            .rev()
            .take(200)
            .collect::<String>()
            .chars()
            .rev()
            .collect();
        return Err(XtaskError::ReleaseStep {
            step: step.to_owned(),
            exit: response.exit,
            detail: tail.trim_end().to_owned(),
        });
    }
    Ok(response)
}

/// The host target triple, probed through `rustc -vV` on the runner seam.
///
/// # Errors
///
/// [`XtaskError::ReleaseStep`] when the probe fails or its output carries
/// no `host:` line.
pub fn host_triple(root: &Path, runner: Runner<'_>) -> XtaskResult<String> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let response = run_cargo(
        "host-probe",
        &["rustc".to_owned(), "-vV".to_owned()],
        root,
        &env,
        runner,
    )?;
    let stdout = String::from_utf8_lossy(&response.stdout);
    for line in stdout.lines() {
        if let Some(host) = line.strip_prefix("host: ") {
            return Ok(host.trim().to_owned());
        }
    }
    Err(XtaskError::ReleaseStep {
        step: "host-probe".to_owned(),
        exit: response.exit,
        detail: "rustc -vV carries no host line".to_owned(),
    })
}

/// Builds the release binary once (`cargo build --release --locked`) under
/// the pinned environment and returns its bytes and digest. No `dist`
/// staging — [`build_artifact`] and [`rebuild_check`] layer on this.
///
/// # Errors
///
/// [`XtaskError::ReleaseStep`] when the build command fails,
/// [`XtaskError::RepoFile`] when the produced binary cannot be read.
fn build_once(
    root: &Path,
    spec: &BuildSpec,
    target: Option<&str>,
    runner: Runner<'_>,
) -> XtaskResult<(Vec<u8>, String)> {
    let mut argv = vec![
        "cargo".to_owned(),
        "build".to_owned(),
        "--release".to_owned(),
        "--locked".to_owned(),
        "--package".to_owned(),
        spec.package.to_owned(),
    ];
    if let Some(triple) = target {
        argv.push("--target".to_owned());
        argv.push(triple.to_owned());
    }
    let env = build_environment(root, spec.source_date_epoch);
    run_cargo("build", &argv, root, &env, runner)?;
    let binary_path = match target {
        Some(triple) => root
            .join("target")
            .join(triple)
            .join("release")
            .join(spec.binary),
        None => root.join("target").join("release").join(spec.binary),
    };
    let bytes = std::fs::read(&binary_path).map_err(|source| io_repo(&binary_path, source))?;
    Ok((bytes.clone(), sha256_hex(&bytes)))
}

/// Builds the release artifact for one target and stages it in `dist` as
/// `<binary>-<triple>` (the host target is probed through the seam when no
/// triple is given).
///
/// # Errors
///
/// [`XtaskError::ReleaseStep`] when the build or the host probe fails,
/// [`XtaskError::RepoFile`] when the produced binary cannot be read.
///
/// # Panics
///
/// Never on real input: the `u64::try_from` on the artifact length only
/// fails past `u64::MAX` bytes, which no file the pipeline stages can
/// reach (the staging write would fail first).
pub fn build_artifact(
    root: &Path,
    spec: &BuildSpec,
    target: Option<&str>,
    dist: &Path,
    runner: Runner<'_>,
) -> XtaskResult<Artifact> {
    let triple = match target {
        Some(triple) => triple.to_owned(),
        None => host_triple(root, runner)?,
    };
    let (bytes, sha256) = build_once(root, spec, target, runner)?;
    let staged = dist.join(format!("{}-{triple}", spec.binary));
    std::fs::create_dir_all(dist).map_err(|source| io_repo(dist, source))?;
    std::fs::write(&staged, &bytes).map_err(|source| io_repo(&staged, source))?;
    Ok(Artifact {
        name: format!("{}-{triple}", spec.binary),
        sha256,
        bytes: u64::try_from(bytes.len()).expect("artifact length fits u64"),
    })
}

/// The A1 byte-identity clause: builds the same spec twice, sweeping the
/// package between the builds so the second build cannot ride incremental
/// state, and compares the binary digests.
///
/// # Errors
///
/// [`XtaskError::ReleaseStep`] when either build or the clean step fails,
/// [`XtaskError::RepoFile`] when a produced binary cannot be read.
pub fn rebuild_check(
    root: &Path,
    spec: &BuildSpec,
    runner: Runner<'_>,
) -> XtaskResult<RebuildVerdict> {
    let (_first_bytes, first) = build_once(root, spec, None, runner)?;
    let clean_argv = vec![
        "cargo".to_owned(),
        "clean".to_owned(),
        "--package".to_owned(),
        spec.package.to_owned(),
    ];
    let env: BTreeMap<String, String> = std::env::vars().collect();
    run_cargo("clean", &clean_argv, root, &env, runner)?;
    let (_second_bytes, second) = build_once(root, spec, None, runner)?;
    let differing = if first == second {
        Vec::new()
    } else {
        vec![spec.binary.to_owned()]
    };
    Ok(RebuildVerdict {
        reproducible: differing.is_empty(),
        digests: [first, second],
        differing,
    })
}

/// Digests every file in `dist` (flat, sorted by name) and writes the
/// `SHA256SUMS` manifest (`<hex>  <name>` lines, `sha256sum -c`
/// compatible); returns the written text.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the directory or a file cannot be read.
pub fn write_checksums(dist: &Path) -> XtaskResult<String> {
    let entries = checksum_entries(dist)?;
    let mut text = String::new();
    for (digest, name) in &entries {
        let _ = writeln!(text, "{digest}  {name}");
    }
    let path = dist.join(CHECKSUMS_FILE);
    std::fs::write(&path, &text).map_err(|source| io_repo(&path, source))?;
    Ok(text)
}

/// The sorted `(digest, name)` entries for every file in `dist` (flat).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the directory or a file cannot be read.
pub fn checksum_entries(dist: &Path) -> XtaskResult<Vec<(String, String)>> {
    let mut entries: Vec<(String, String)> = Vec::new();
    let read = std::fs::read_dir(dist).map_err(|source| io_repo(dist, source))?;
    for entry in read.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() || path.file_name().is_some_and(|name| name == CHECKSUMS_FILE) {
            continue;
        }
        let bytes = std::fs::read(&path).map_err(|source| io_repo(&path, source))?;
        let name = path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().to_string());
        entries.push((sha256_hex(&bytes), name));
    }
    entries.sort_by(|a, b| a.1.cmp(&b.1));
    Ok(entries)
}

/// SHA-256 of a byte slice, hex-encoded lowercase.
#[must_use]
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for byte in digest {
        let _ = FmtWrite::write_fmt(&mut hex, format_args!("{byte:02x}"));
    }
    hex
}

/// One package row of `Cargo.lock` (the SBOM component source).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockComponent {
    /// The package name.
    pub name: String,
    /// The package version.
    pub version: String,
}

#[derive(Deserialize)]
struct CargoLock {
    #[serde(default)]
    package: Vec<LockPackage>,
}

#[derive(Deserialize)]
struct LockPackage {
    name: String,
    version: String,
}

/// Parses the workspace `Cargo.lock` into its package components (the
/// registry dependencies the release ships with).
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the lockfile cannot be read,
/// [`XtaskError::FrontMatter`] (the manifest-field analogue) when it is
/// not valid TOML.
pub fn parse_cargo_lock(lock_text: &str) -> XtaskResult<Vec<LockComponent>> {
    let lock: CargoLock = toml::from_str(lock_text).map_err(|detail| XtaskError::FrontMatter {
        milestone: "Cargo.lock".to_owned(),
        detail: detail.to_string(),
    })?;
    Ok(lock
        .package
        .into_iter()
        .map(|package| LockComponent {
            name: package.name,
            version: package.version,
        })
        .collect())
}

/// Renders the deterministic `CycloneDX` 1.5 document: the application
/// component first, then every `Cargo.lock` package as a `library`
/// component with its `pkg:cargo` purl. No timestamp, no serial number —
/// the SBOM is byte-stable for the same lockfile (nothing keyed or cached
/// ever sees the wall clock).
#[must_use]
pub fn cyclonedx_sbom(
    components: &[LockComponent],
    app_name: &str,
    app_version: &str,
) -> serde_json::Value {
    let rendered: Vec<serde_json::Value> = components
        .iter()
        .map(|component| {
            let purl = format!("pkg:cargo/{}@{}", component.name, component.version);
            serde_json::json!({
                "type": "library",
                "bom-ref": purl,
                "name": component.name,
                "version": component.version,
                "purl": purl,
            })
        })
        .collect();
    serde_json::json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.5",
        "version": 1,
        "metadata": {
            "component": {
                "type": "application",
                "name": app_name,
                "version": app_version,
            }
        },
        "components": rendered,
    })
}

/// Writes the SBOM for the workspace `Cargo.lock` into `dist` as
/// `<app>-<version>.cdx.json` (pretty JSON, trailing newline); returns the
/// path.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the lockfile cannot be read,
/// [`XtaskError::FrontMatter`] when it is not valid TOML,
/// [`XtaskError::RepoFile`] when the SBOM cannot be written.
///
/// # Panics
///
/// Never on real input: the `serde_json` rendering of a
/// `serde_json::Value` cannot fail.
pub fn write_sbom(
    root: &Path,
    dist: &Path,
    app_name: &str,
    app_version: &str,
) -> XtaskResult<PathBuf> {
    let lock_path = root.join("Cargo.lock");
    let lock_text =
        std::fs::read_to_string(&lock_path).map_err(|source| io_repo(&lock_path, source))?;
    let components = parse_cargo_lock(&lock_text)?;
    let sbom = cyclonedx_sbom(&components, app_name, app_version);
    let path = dist.join(format!("{app_name}-{app_version}.cdx.json"));
    std::fs::create_dir_all(dist).map_err(|source| io_repo(dist, source))?;
    std::fs::write(
        &path,
        format!(
            "{}\n",
            serde_json::to_string_pretty(&sbom).expect("value serializes")
        ),
    )
    .map_err(|source| io_repo(&path, source))?;
    Ok(path)
}

/// The checked-out commit's unix epoch, read through the seam
/// (`git log -1 --format=%ct`): the default `SOURCE_DATE_EPOCH` for local
/// release builds — deterministic for one checkout, never the wall clock.
/// CI derives the tag commit's epoch in the workflow and passes it
/// explicitly.
///
/// # Errors
///
/// [`XtaskError::ReleaseStep`] when the probe fails or prints no integer.
pub fn commit_epoch(root: &Path, runner: Runner<'_>) -> XtaskResult<u64> {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let response = run_cargo(
        "epoch",
        &[
            "git".to_owned(),
            "log".to_owned(),
            "-1".to_owned(),
            "--format=%ct".to_owned(),
        ],
        root,
        &env,
        runner,
    )?;
    let stdout = String::from_utf8_lossy(&response.stdout);
    stdout
        .trim()
        .parse::<u64>()
        .map_err(|_detail| XtaskError::ReleaseStep {
            step: "epoch".to_owned(),
            exit: response.exit,
            detail: format!("git log -1 --format=%ct printed {stdout:?}"),
        })
}

/// Reads the workspace version from the root `Cargo.toml`
/// (`[workspace.package] version`) so the release tag default cannot drift
/// from the shipped crate versions.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest is unreadable,
/// [`XtaskError::FrontMatter`] when the version key is absent.
pub fn workspace_version(root: &Path) -> XtaskResult<String> {
    let manifest_path = root.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&manifest_path)
        .map_err(|source| io_repo(&manifest_path, source))?;
    for line in manifest.lines() {
        if let Some(rest) = line.trim().strip_prefix("version") {
            let Some(value) = rest.trim().strip_prefix('=') else {
                continue;
            };
            let value = value.trim().trim_matches('"');
            if !value.is_empty() {
                return Ok(value.to_owned());
            }
        }
    }
    Err(XtaskError::FrontMatter {
        milestone: "Cargo.toml".to_owned(),
        detail: "workspace version is missing".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake runner that answers every request with a zero exit and the
    /// scripted stdout (the T2 shape `ToolResponse::plain` documents).
    fn ok_runner(
        stdout: &'static str,
    ) -> impl FnMut(&ToolRequest) -> Result<ToolResponse, Diagnostic> {
        move |_request| Ok(ToolResponse::plain(0, stdout, ""))
    }

    #[test]
    fn host_triple_reads_the_rustc_host_line() {
        let root = std::env::temp_dir();
        let mut runner = ok_runner(
            "rustc 1.99.1 (58cf8f9c3 2026-10-13)\nbinary: rustc\nhost: aarch64-unknown-linux-gnu\n",
        );
        let host = host_triple(&root, &mut runner).expect("host line parses");
        assert_eq!(host, "aarch64-unknown-linux-gnu");
    }

    #[test]
    fn cyclonedx_is_deterministic_and_names_every_component() {
        let components = vec![
            LockComponent {
                name: "serde".to_owned(),
                version: "1.0.228".to_owned(),
            },
            LockComponent {
                name: "thiserror".to_owned(),
                version: "2.0.17".to_owned(),
            },
        ];
        let first = cyclonedx_sbom(&components, "hobereau", "0.1.0");
        let second = cyclonedx_sbom(&components, "hobereau", "0.1.0");
        assert_eq!(first, second, "the SBOM is byte-stable");
        assert_eq!(first["bomFormat"], "CycloneDX");
        assert_eq!(first["specVersion"], "1.5");
        assert_eq!(first["metadata"]["component"]["name"], "hobereau");
        let rendered = first["components"].as_array().expect("components array");
        assert_eq!(rendered.len(), 2);
        assert_eq!(rendered[0]["purl"], "pkg:cargo/serde@1.0.228");
        assert_eq!(rendered[0]["bom-ref"], rendered[0]["purl"]);
    }

    #[test]
    fn checksum_entries_skip_dirs_and_the_checksums_file() {
        let dist = std::env::temp_dir().join(format!("xtask-release-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dist);
        std::fs::create_dir_all(&dist).expect("dist dir");
        std::fs::write(dist.join("b.bin"), b"two").expect("fixture");
        std::fs::write(dist.join("a.bin"), b"one").expect("fixture");
        std::fs::write(dist.join(CHECKSUMS_FILE), "stale\n").expect("stale checksums");
        std::fs::create_dir_all(dist.join("nested")).expect("nested dir");
        let entries = checksum_entries(&dist).expect("entries read");
        assert_eq!(
            entries,
            vec![
                (sha256_hex(b"one"), String::from("a.bin")),
                (sha256_hex(b"two"), String::from("b.bin")),
            ],
            "sorted by name, the stale checksums file and directories excluded"
        );
        let _ = std::fs::remove_dir_all(&dist);
    }
}
