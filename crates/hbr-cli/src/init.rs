//! The `hobereau init` implementation (HM-54 A1): detect the project
//! inputs at the given root, write a minimal schema-valid `hobereau.toml`
//! and add the `.gitignore` entries — never overwriting an existing
//! manifest without `--force`.

use std::fs;
use std::path::Path;

use hbr_import::detect::detect;
use hbr_import::detect::{Detection, ProjectKind};
use hbr_model::Manifest;

use crate::error::{CliError, CliResult};

/// The `.gitignore` entries `init` maintains (the paths `hobereau clean`
/// removes; existing `.gitignore` files are only ever appended to).
const GITIGNORE_ENTRIES: [&str; 2] = ["/build", "/.hobereau"];

/// The init report JSON's schema label (versioned, additive changes only).
pub const INIT_SCHEMA: &str = "init-report-v1";

/// The `--force` result of one init run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ManifestWrite {
    /// No manifest existed; the minimal one was written.
    Written,
    /// A manifest existed and `--force` overwrote it.
    Forced,
}

/// One init outcome: what was detected, what was written.
pub struct InitOutcome {
    /// The detected inputs (sorted by path).
    pub detected: Vec<Detection>,
    /// The project name the generated manifest carries (the parsed
    /// package name for a `SwiftPM` package, the directory stem
    /// otherwise).
    pub project_name: String,
    /// Whether the manifest was written or force-overwritten.
    pub manifest_write: ManifestWrite,
    /// The `.gitignore` entries actually appended (empty when all were
    /// present already).
    pub gitignore_added: Vec<String>,
}

/// Runs `hobereau init` over `root` (A1): detect, write the minimal
/// schema-valid manifest (refusing an existing one without `force`) and
/// append the missing `.gitignore` entries. The written manifest is
/// validated by parsing it back through [`Manifest::from_toml_str`] — the
/// phase-1 schema check itself.
///
/// # Errors
///
/// [`CliError::Failure`] riding [`hbr_import::ImportError::diagnostic`]
/// when detection finds nothing or a parser rejects the input;
/// [`CliError::InitRefusesOverwrite`] when a manifest exists without
/// `--force` (A1); [`CliError::ManifestInvalid`] when the generated text
/// fails the schema (a defect, never expected).
pub fn run_init(root: &Path, label: &str, force: bool) -> CliResult<InitOutcome> {
    let detected = detect(root).map_err(|error| CliError::Failure(error.diagnostic()))?;

    let manifest_path = root.join("hobereau.toml");
    let manifest_write = if manifest_path.exists() && !force {
        return Err(CliError::InitRefusesOverwrite {
            root: label.to_owned(),
        });
    } else if manifest_path.exists() {
        ManifestWrite::Forced
    } else {
        ManifestWrite::Written
    };

    let name = project_name(root, &detected)?;
    let text = minimal_manifest(&name);
    // A1's "validates against the schema": the generated text must parse
    // back through the phase-1 schema loader before it touches the disk.
    Manifest::from_toml_str(&text).map_err(|error| CliError::ManifestInvalid {
        detail: error.to_string(),
    })?;
    fs::write(&manifest_path, &text).map_err(|source| CliError::Orchestration {
        detail: format!("cannot write {}: {source}", manifest_path.display()),
    })?;

    let gitignore_added = add_gitignore_entries(root)?;
    Ok(InitOutcome {
        detected,
        project_name: name,
        manifest_write,
        gitignore_added,
    })
}

/// Runs `hobereau init` over `root` and returns the outcome together
/// with its machine JSON (the A.11 one-final-JSON object; deterministic).
///
/// # Errors
///
/// Rides through from [`run_init`].
pub fn init_run(
    root: &Path,
    label: &str,
    force: bool,
) -> CliResult<(InitOutcome, serde_json::Value)> {
    let outcome = run_init(root, label, force)?;
    let value = serde_json::json!({
        "schema": INIT_SCHEMA,
        "root": label,
        "detected": outcome.detected.iter().map(|detection| {
            serde_json::json!({
                "kind": detection.kind.as_str(),
                "path": detection.path,
                "name": detection.name,
            })
        }).collect::<Vec<_>>(),
        "project_name": outcome.project_name,
        "manifest": match outcome.manifest_write {
            ManifestWrite::Written => "written",
            ManifestWrite::Forced => "forced",
        },
        "forced": outcome.manifest_write == ManifestWrite::Forced,
        "gitignore_added": outcome.gitignore_added,
    });
    Ok((outcome, value))
}

/// The deterministic human rendering (A3): one line per detected input,
/// the manifest result and the appended `.gitignore` entries.
#[must_use]
pub fn render_human(root_label: &str, outcome: &InitOutcome) -> String {
    use std::fmt::Write as IoFmtWrite;

    let mut out = String::new();
    let _ = write!(out, "init: {root_label}");
    for detection in &outcome.detected {
        let _ = write!(
            out,
            "\n  detected {} {} ({})",
            detection.kind.as_str(),
            detection.path,
            detection.name
        );
    }
    let manifest_line = match outcome.manifest_write {
        ManifestWrite::Written => "\n  wrote hobereau.toml (schema-valid minimal manifest)",
        ManifestWrite::Forced => {
            "\n  overwrote hobereau.toml (--force; schema-valid minimal manifest)"
        }
    };
    out.push_str(manifest_line);
    if outcome.gitignore_added.is_empty() {
        out.push_str("\n  .gitignore: nothing to add");
    } else {
        let _ = write!(
            out,
            "\n  .gitignore: added {}",
            outcome.gitignore_added.join(" ")
        );
    }
    out
}

/// The project name the manifest carries: the parsed package name for a
/// `SwiftPM` package (the real HM-23 seam), the directory stem for
/// Xcode projects and workspaces.
fn project_name(root: &Path, detected: &[Detection]) -> CliResult<String> {
    let first = &detected[0];
    match first.kind {
        ProjectKind::SwiftPackage => {
            let text = fs::read_to_string(root.join(&first.path)).map_err(|source| {
                CliError::Failure(
                    hbr_import::ImportError::InputUnreadable {
                        detail: format!("cannot read {}: {source}", first.path),
                    }
                    .diagnostic(),
                )
            })?;
            let manifest = hbr_swiftpm::parse_manifest(&text).map_err(|reason| {
                CliError::Failure(
                    hbr_swiftpm::SwiftpmError::ManifestUnsupported { reason }.diagnostic(),
                )
            })?;
            Ok(manifest.name)
        }
        ProjectKind::XcodeProject | ProjectKind::XcodeWorkspace => Ok(first.name.clone()),
    }
}

/// The minimal phase-1 manifest text (deterministic; A1's schema-valid
/// output). Non-macos platforms are deliberately not generated: the
/// phase-1 schema carries macOS only (HM-66 expands it).
fn minimal_manifest(name: &str) -> String {
    format!(
        "# Generated by `hobereau init` (HM-54): the minimal phase-1 manifest.\n\
         # The schema is additive (A.11); extend it per the docs.\n\
         [project]\n\
         name = \"{name}\"\n\
         platforms = [\"macos\"]\n\
         min_os = \"13.0\"\n"
    )
}

/// Appends the missing `.gitignore` entries; an existing `.gitignore` is
/// only ever appended to (A1 protects the manifest; the ignore file gets
/// the same conservative treatment).
fn add_gitignore_entries(root: &Path) -> CliResult<Vec<String>> {
    let path = root.join(".gitignore");
    let existing = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(source) if source.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(source) => {
            return Err(CliError::Orchestration {
                detail: format!("cannot read {}: {source}", path.display()),
            });
        }
    };
    let mut added = Vec::new();
    let mut text = existing.clone();
    for entry in GITIGNORE_ENTRIES {
        if existing.lines().any(|line| line.trim() == entry) {
            continue;
        }
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(entry);
        text.push('\n');
        added.push(entry.to_owned());
    }
    if !added.is_empty() {
        fs::write(&path, &text).map_err(|source| CliError::Orchestration {
            detail: format!("cannot write {}: {source}", path.display()),
        })?;
    }
    Ok(added)
}
