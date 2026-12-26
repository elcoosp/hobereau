//! The `xtask` binary: `cargo xtask gates`, `cargo xtask docs-check`,
//! `cargo xtask api-snapshot`/`api-gate` (HM-125 A1),
//! `cargo xtask ga-check`/`ga-gaps` (HM-126), `cargo xtask
//! docs-site` (HM-117), `cargo xtask codegen`, `cargo xtask release`
//! (HM-32), `cargo xtask corpus` (HM-33), `cargo xtask oracle` (HM-39),
//! `cargo xtask argv-oracle` (HM-40) and `cargo xtask bench` (HM-65).

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use hbr_diag::render_human;
use hbr_exec::{RealDriver, ToolDriver};
use xtask::api;
use xtask::argv_oracle;
use xtask::bench;
use xtask::canary;
use xtask::corpus;
use xtask::docs_check;
use xtask::docs_site;
use xtask::fuzz;
use xtask::ga;
use xtask::gates;
use xtask::gen_monorepo;
use xtask::mutants;
use xtask::oracle;
use xtask::parity;
use xtask::release::{self, BuildSpec};
use xtask::scoreboard;
use xtask::security;
use xtask::wwdc;

/// The repository root: the workspace containing this crate.
#[must_use]
pub fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from("."))
}

const USAGE: &str = "usage: cargo xtask <gates|docs-check|fuzz-check|security-check|api-snapshot|api-gate|ga-check|ga-gaps|docs-site \
<generate|check|links|snippets>|codegen|release \
<build|checksums|sbom|rebuild-check>|corpus \
<run|validate|ledger|report|gaps>|oracle \
<diff|refresh>|argv-oracle <diff|refresh>|canary|wwdc-cycle|mutants-check|bench <claims|scenarios|gate \
[--update-baseline]|slo [--strict]|bisect <claim>>";

/// Regenerates the checked-in `crates/hbr-diag/src/codes.rs` from the
/// registry (HM-06 A1): adding a code requires editing only the registry.
fn run_codegen(root: &Path) -> Result<usize, xtask::error::XtaskError> {
    let registry_path = root.join("crates/hbr-diag/registry.toml");
    let registry_text = std::fs::read_to_string(&registry_path).map_err(|source| {
        xtask::error::XtaskError::RepoFile {
            path: registry_path,
            source,
        }
    })?;
    let generated = hbr_diag::codegen::generate_codes(&registry_text).map_err(|_detail| {
        xtask::error::XtaskError::GateFailed {
            gate: "codegen",
            exit: 1,
        }
    })?;
    let count = generated.matches("pub const").count() / 2;
    let codes_path = root.join("crates/hbr-diag/src/codes.rs");
    std::fs::write(&codes_path, &generated).map_err(|source| {
        xtask::error::XtaskError::RepoFile {
            path: codes_path,
            source,
        }
    })?;
    Ok(count)
}

/// The `cargo xtask docs-site` surface (HM-117): `generate` writes the
/// generated page set into the committed tree, `check` fails on a stale
/// page (A1), `links` runs the link check (A3) and `snippets` executes
/// every tagged shell snippet against the fixture project with the real
/// `hobereau` binary (A2).
fn run_docs_site(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    match args.first().map(String::as_str) {
        Some("generate") => docs_site::generate(root).map(|report| {
            println!(
                "docs-site generate ok: {} generated pages, {} released minor(s) listed",
                report.reference_pages, report.released_minors,
            );
            ExitCode::SUCCESS
        }),
        Some("check") => docs_site::check(root).map(|report| {
            println!(
                "docs-site check ok: {} generated pages are fresh, \
                 {} released minor(s) listed",
                report.reference_pages, report.released_minors,
            );
            ExitCode::SUCCESS
        }),
        Some("links") => docs_site::link_check(root).map(|report| {
            println!(
                "docs-site links ok: {} pages walked, {} links resolved",
                report.pages_walked, report.links_checked,
            );
            ExitCode::SUCCESS
        }),
        Some("snippets") => {
            let binary = snippet_binary(root)?;
            docs_site::run_snippets(root, &binary).map(|report| {
                println!(
                    "docs-site snippets ok: {} executed, {} skipped (macos-tagged)",
                    report.executed, report.skipped_macos,
                );
                ExitCode::SUCCESS
            })
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

/// The `hobereau` binary the snippet runner spawns: `HOBEREAU_BIN` when
/// set, otherwise the workspace dev build (`target/debug/hobereau`).
fn snippet_binary(root: &Path) -> Result<PathBuf, xtask::error::XtaskError> {
    if let Ok(from_env) = std::env::var("HOBEREAU_BIN") {
        return Ok(PathBuf::from(from_env));
    }
    let dev = root.join("target/debug/hobereau");
    if dev.is_file() {
        return Ok(dev);
    }
    Err(xtask::error::XtaskError::DocsSiteStep {
        step: "snippets".to_owned(),
        detail: "no hobereau binary: set HOBEREAU_BIN or run `cargo build -p hbr-cli --bin \
                 hobereau` first"
            .to_owned(),
    })
}

fn main() -> ExitCode {
    let root = repo_root();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let outcome: Result<ExitCode, xtask::error::XtaskError> = match args.first().map(String::as_str)
    {
        Some("gates") => gates::run_gates_default(&root).map(|()| ExitCode::SUCCESS),
        Some("api-snapshot") => {
            api::update_snapshots(&root, &mut api::real_runner()).map(|written| {
                println!(
                    "api-snapshot ok: {written} snapshot(s) written to {}",
                    api::SNAPSHOTS_DIR
                );
                ExitCode::SUCCESS
            })
        }
        Some("api-gate") => api::api_gate(&root, &mut api::real_runner()).map(|report| {
            println!("{}", report.summary());
            ExitCode::SUCCESS
        }),
        Some("ga-check") => ga::check(&root, &mut api::real_runner()).map(|report| {
            println!("{}", report.summary());
            ExitCode::SUCCESS
        }),
        Some("ga-gaps") => ga::refresh_known_gaps(&root).map(|written| {
            println!(
                "ga-gaps ok: {written} known-gap entry(ies) rendered to {}",
                ga::KNOWN_GAPS_PATH
            );
            ExitCode::SUCCESS
        }),
        Some("docs-check") => docs_check::check(&root).map(|report| {
            println!(
                "docs-check ok: {} milestones, {} index rows, architecture v2: {}, \
                 archived v1: {}, claims: {}",
                report.milestones_checked,
                report.index_rows_parsed,
                report.architecture_v2_present,
                report.archive_v1_present,
                report.claims_checked,
            );
            ExitCode::SUCCESS
        }),
        Some("mutants-check") => mutants::check(&root).map(|report| {
            println!(
                "mutants-check ok: {} floors, {} history entries ({} noted), lanes {:?}",
                report.floors.len(),
                report.history_entries,
                report.noted_entries,
                report.workflows
            );
            ExitCode::SUCCESS
        }),
        Some("fuzz-check") => fuzz::check(&root).map(|report| {
            println!(
                "fuzz-check ok: {} targets cover {} parser crates, {} allowlisted, \
                 {} detected parser crates, {} seeds (max {} bytes)",
                report.targets_checked,
                report.covered_crates,
                report.allowlisted_crates,
                report.detected_parser_crates,
                report.seeds,
                report.max_seed_bytes,
            );
            ExitCode::SUCCESS
        }),
        Some("security-check") => security::check(&root).map(|report| {
            println!(
                "security-check ok: {} entry points ({} fuzz-covered, {} test-covered), \
                 surfaces: repo_contents {}, remote_cache {}, downloaded_binaries {}, \
                 network_apis {}, environment {}; vet: {} exempted, {} audited; \
                 release supply checks verified: {}",
                report.entries_checked,
                report.fuzz_covered,
                report.test_covered,
                report.surface_entries(security::Surface::RepoContents),
                report.surface_entries(security::Surface::RemoteCache),
                report.surface_entries(security::Surface::DownloadedBinaries),
                report.surface_entries(security::Surface::NetworkApis),
                report.surface_entries(security::Surface::Environment),
                report.vet_exempted,
                report.vet_audited,
                report.release_checks,
            );
            ExitCode::SUCCESS
        }),
        Some("codegen") => run_codegen(&root).map(|count| {
            println!("codegen ok: wrote {count} code constants to crates/hbr-diag/src/codes.rs");
            ExitCode::SUCCESS
        }),
        Some("release") => run_release(&root, &args[1..]),
        Some("docs-site") => run_docs_site(&root, &args[1..]),
        Some("corpus") => run_corpus(&root, &args[1..]),
        Some("oracle") => run_oracle(&root, &args[1..]),
        Some("argv-oracle") => run_argv_oracle(&root, &args[1..]),
        Some("canary") => run_canary(&root, &args[1..]),
        Some("wwdc-cycle") => run_wwdc_cycle(&root),
        Some("bench") => run_bench(&root, &args[1..]),
        Some("gen-monorepo") => {
            if let Some(flags) = gen_monorepo::parse_flags(&args[1..]) {
                gen_monorepo::run(&flags).map(|()| ExitCode::SUCCESS)
            } else {
                eprintln!(
                    "usage: cargo xtask gen-monorepo --out DIR --targets N --closure N [--files N]"
                );
                Ok(ExitCode::from(2))
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    match outcome {
        Ok(code) => code,
        Err(error) => {
            eprintln!("{}", render_human(&error.diagnostic()));
            ExitCode::FAILURE
        }
    }
}

/// The parsed `cargo xtask release` flag set (all optional; the defaults
/// come from the workspace itself).
struct ReleaseFlags {
    tag: Option<String>,
    target: Option<String>,
    epoch: Option<u64>,
    dist: Option<PathBuf>,
}

/// Parses the `--tag/--target/--epoch/--dist` flag pairs; `None` on an
/// unknown or dangling flag (the caller prints the usage line and exits
/// with the usage code).
fn parse_release_flags(args: &[String]) -> Option<ReleaseFlags> {
    let mut flags = ReleaseFlags {
        tag: None,
        target: None,
        epoch: None,
        dist: None,
    };
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1)?;
        match args[index].as_str() {
            "--tag" => flags.tag = Some(value.clone()),
            "--target" => flags.target = Some(value.clone()),
            "--dist" => flags.dist = Some(PathBuf::from(value)),
            "--epoch" => flags.epoch = Some(value.parse().ok()?),
            _ => return None,
        }
        index += 2;
    }
    Some(flags)
}

/// Runs one `cargo xtask release <build|checksums|sbom|rebuild-check>`
/// command (HM-32): every spawn rides the `hbr-exec` [`RealDriver`] seam
/// (HM-07 A1). The default tag is `v<workspace version>`, the default
/// epoch is the checked-out commit's (`git log -1 --format=%ct`), the
/// default dist dir is `dist/`.
///
/// # Errors
///
/// [`xtask::error::XtaskError::ReleaseStep`] when a build/probe/clean step
/// fails or a rebuild verdict is not reproducible,
/// [`xtask::error::XtaskError::RepoFile`] /
/// [`xtask::error::XtaskError::FrontMatter`] when the workspace manifest
/// or lockfile cannot serve the pipeline.
fn run_release(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let driver = RealDriver::new();
    let mut runner = |request: &hbr_exec::ToolRequest| driver.run(request);
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    // The flags trail the subcommand (`release build --tag v0.1.0`).
    let Some(flags) = parse_release_flags(&args[1..]) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let dist = flags.dist.clone().unwrap_or_else(|| PathBuf::from("dist"));
    let version = release::workspace_version(root)?;
    let tag = flags.tag.clone().unwrap_or_else(|| format!("v{version}"));
    let epoch = match flags.epoch {
        Some(epoch) => epoch,
        None => release::commit_epoch(root, &mut runner)?,
    };
    let spec = BuildSpec {
        tag: tag.clone(),
        source_date_epoch: epoch,
        package: "hbr-cli",
        binary: "hobereau",
    };
    match command {
        "build" => {
            let artifact =
                release::build_artifact(root, &spec, flags.target.as_deref(), &dist, &mut runner)?;
            release::write_checksums(&dist)?;
            let sbom = release::write_sbom(root, &dist, "hobereau", &version)?;
            let manifest = serde_json::json!({
                "tag": tag,
                "source_date_epoch": epoch,
                "target": flags.target.clone().unwrap_or_else(|| String::from("host")),
                "artifacts": [artifact],
                "checksums": release::CHECKSUMS_FILE,
                "sbom": sbom
                    .file_name()
                    .map_or_else(String::new, |name| name.to_string_lossy().to_string()),
            });
            println!(
                "{}",
                serde_json::to_string_pretty(&manifest).expect("value serializes")
            );
        }
        "checksums" => {
            let text = release::write_checksums(&dist)?;
            print!("{text}");
        }
        "sbom" => {
            let path = release::write_sbom(root, &dist, "hobereau", &version)?;
            println!("sbom written: {}", path.display());
        }
        "rebuild-check" => {
            let verdict = release::rebuild_check(root, &spec, &mut runner)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            if !verdict.reproducible {
                return Err(xtask::error::XtaskError::ReleaseStep {
                    step: "rebuild-check".to_owned(),
                    exit: 1,
                    detail: format!(
                        "the second build differs ({} != {}): {}",
                        verdict.digests[0],
                        verdict.digests[1],
                        verdict.differing.join(", "),
                    ),
                });
            }
        }
        _ => {
            eprintln!("{USAGE}");
            return Ok(ExitCode::from(2));
        }
    }
    Ok(ExitCode::SUCCESS)
}

/// The parsed `cargo xtask corpus` flag set (all optional).
struct CorpusFlags {
    manifest: Option<PathBuf>,
    ledger: Option<PathBuf>,
    attempts: usize,
    /// The gaps ratchet path (`report`/`gaps`).
    gaps: Option<PathBuf>,
    /// The scoreboard output path override (`report`).
    out: Option<PathBuf>,
    /// The A3/A4 enforcement mode (`report --check` / `gaps check`).
    check: bool,
}

/// Parses the `--manifest/--ledger/--attempts/--gaps/--out` flag pairs and
/// the bare `--check` flag; `None` on an unknown or dangling flag (the
/// caller prints the usage line and exits with the usage code).
fn parse_corpus_flags(args: &[String]) -> Option<CorpusFlags> {
    let mut flags = CorpusFlags {
        manifest: None,
        ledger: None,
        attempts: corpus::DEFAULT_ATTEMPTS,
        gaps: None,
        out: None,
        check: false,
    };
    let mut index = 0;
    while index < args.len() {
        // The bare `--check` flag and the `gaps <check|refresh>` positional
        // subcommand (read by the gaps branch) carry no value.
        if args[index].as_str() == "--check"
            || args[index].as_str() == "check"
            || args[index].as_str() == "refresh"
        {
            flags.check = true;
            index += 1;
            continue;
        }
        let value = args.get(index + 1)?;
        match args[index].as_str() {
            "--manifest" => flags.manifest = Some(PathBuf::from(value)),
            "--ledger" => flags.ledger = Some(PathBuf::from(value)),
            "--attempts" => flags.attempts = value.parse().ok()?,
            "--gaps" => flags.gaps = Some(PathBuf::from(value)),
            "--out" => flags.out = Some(PathBuf::from(value)),
            _ => return None,
        }
        index += 2;
    }
    Some(flags)
}

/// Runs one `cargo xtask corpus <run|validate|ledger>` command (HM-33):
/// every spawn rides the `hbr-exec` [`RealDriver`] seam (HM-07 A1). The
/// `run` verdict maps to the A.11 exit codes — `0` when R0 passes, `1`
/// when an entry regresses (stop-ship), `2` when the run refuses on a
/// non-macOS host (HM-33 A1: the corpus runs only on macOS CI).
///
/// # Errors
///
/// [`xtask::error::XtaskError::CorpusStep`] when a build/probe/verify/diff
/// step fails, [`xtask::error::XtaskError::RepoFile`] /
/// [`xtask::error::XtaskError::FrontMatter`] when the manifest or ledger
/// cannot serve the command.
fn run_corpus(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let driver = RealDriver::new();
    let mut runner = |request: &hbr_exec::ToolRequest| driver.run(request);
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    // The flags trail the subcommand (`corpus run --attempts 2`).
    let Some(flags) = parse_corpus_flags(&args[1..]) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match command {
        "run" => {
            let verdict = corpus::run(
                root,
                flags.manifest.as_deref(),
                flags.ledger.as_deref(),
                flags.attempts,
                &mut runner,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            if verdict.refused {
                // A1: the corpus runs only on macOS CI — on this host the
                // command cannot run (the usage code, with the verdict
                // printed as the evidence).
                return Ok(ExitCode::from(2));
            }
            if !verdict.reproducible {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        "validate" => {
            let entries = corpus::load_manifest(root, flags.manifest.as_deref())?;
            println!(
                "corpus validate ok: {} entries ({} manifest schema)",
                entries.len(),
                corpus::MANIFEST_SCHEMA
            );
            Ok(ExitCode::SUCCESS)
        }
        "ledger" => {
            let path = flags
                .ledger
                .clone()
                .unwrap_or_else(|| root.join(corpus::DEFAULT_LEDGER));
            // A query command: an absent ledger is an empty one (nothing
            // recorded yet), not an error; a corrupt one still is.
            let rows = if path.exists() {
                corpus::read_ledger(&path)?
            } else {
                Vec::new()
            };
            if rows.is_empty() {
                println!("corpus ledger empty at {}", path.display());
            }
            for row in &rows {
                println!("{}", corpus::ledger_row_json(row));
            }
            Ok(ExitCode::SUCCESS)
        }
        // The HM-120 compatibility scoreboard: the per-project status, R0
        // result and speedup vs xcodebuild, generated from the ledger rows
        // the run appended (A2); `--check` enforces A3/A4 (a failure
        // without an assigned gap or HBR code, a stale gap or a ghost
        // milestone reference breaks the check).
        "report" => {
            let entries = corpus::load_manifest(root, flags.manifest.as_deref())?;
            let ledger_path = flags
                .ledger
                .clone()
                .unwrap_or_else(|| root.join(corpus::DEFAULT_LEDGER));
            // An absent ledger is an empty one: the fresh-corpus state
            // publishes honest `not-run` rows, not an error.
            let rows = if ledger_path.is_file() {
                corpus::read_ledger(&ledger_path)?
            } else {
                Vec::new()
            };
            let gaps_path = flags
                .gaps
                .clone()
                .unwrap_or_else(|| root.join(scoreboard::DEFAULT_GAPS));
            let gaps = if gaps_path.is_file() {
                let text = std::fs::read_to_string(&gaps_path).map_err(|source| {
                    xtask::error::XtaskError::RepoFile {
                        path: gaps_path.clone(),
                        source,
                    }
                })?;
                scoreboard::parse_gaps(&text)?
            } else {
                Vec::new()
            };
            let verdict = scoreboard::build_report(&entries, &rows, &gaps, root)
                .with_parity(parity::collect(root)?);
            let markdown = scoreboard::render_markdown(&verdict);
            let written = scoreboard::write_report(root, flags.out.as_deref(), &markdown)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            eprintln!("scoreboard written to {}", written.display());
            if flags.check && !verdict.ok {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        // The gaps ratchet (A4): `check` enforces the milestone references
        // and the monotone shrink; `refresh` removes the gaps of projects
        // that now pass and never adds one.
        "gaps" => {
            let command = args.get(1).map(String::as_str);
            if command != Some("check") && command != Some("refresh") {
                eprintln!("{USAGE}");
                return Ok(ExitCode::from(2));
            }
            if command == Some("refresh") {
                let ledger_path = flags
                    .ledger
                    .clone()
                    .unwrap_or_else(|| root.join(corpus::DEFAULT_LEDGER));
                let gaps_path = flags
                    .gaps
                    .clone()
                    .unwrap_or_else(|| root.join(scoreboard::DEFAULT_GAPS));
                let removed = scoreboard::refresh_gaps(&ledger_path, &gaps_path)?;
                if removed.is_empty() {
                    println!("corpus gaps refresh: nothing to shrink");
                }
                for id in &removed {
                    println!("removed gap for {id} (the project now passes)");
                }
                return Ok(ExitCode::SUCCESS);
            }
            let entries = corpus::load_manifest(root, flags.manifest.as_deref())?;
            let ledger_path = flags
                .ledger
                .clone()
                .unwrap_or_else(|| root.join(corpus::DEFAULT_LEDGER));
            let rows = if ledger_path.is_file() {
                corpus::read_ledger(&ledger_path)?
            } else {
                Vec::new()
            };
            let gaps_path = flags
                .gaps
                .clone()
                .unwrap_or_else(|| root.join(scoreboard::DEFAULT_GAPS));
            let gaps = if gaps_path.is_file() {
                let text = std::fs::read_to_string(&gaps_path).map_err(|source| {
                    xtask::error::XtaskError::RepoFile {
                        path: gaps_path.clone(),
                        source,
                    }
                })?;
                scoreboard::parse_gaps(&text)?
            } else {
                Vec::new()
            };
            let verdict = scoreboard::build_report(&entries, &rows, &gaps, root);
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            if !verdict.ok {
                return Ok(ExitCode::FAILURE);
            }
            Ok(ExitCode::SUCCESS)
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

/// The parsed `cargo xtask oracle` flag set (all optional; the defaults
/// are the checked-in `tools/oracle/` layout).
struct OracleFlags {
    tuples: Option<PathBuf>,
    captures: Option<PathBuf>,
    ratchet: Option<PathBuf>,
    json: bool,
}

/// Parses the `--tuples/--captures/--ratchet/--json` flag pairs; `None`
/// on an unknown or dangling flag (the caller prints the usage line and
/// exits with the usage code).
fn parse_oracle_flags(args: &[String]) -> Option<OracleFlags> {
    let mut flags = OracleFlags {
        tuples: None,
        captures: None,
        ratchet: None,
        json: false,
    };
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--json" => flags.json = true,
            "--tuples" | "--captures" | "--ratchet" => {
                let value = args.get(index + 1)?;
                match args[index].as_str() {
                    "--tuples" => flags.tuples = Some(PathBuf::from(value)),
                    "--captures" => flags.captures = Some(PathBuf::from(value)),
                    _ => flags.ratchet = Some(PathBuf::from(value)),
                }
                index += 1;
            }
            _ => return None,
        }
        index += 1;
    }
    Some(flags)
}

/// Runs one `cargo xtask oracle <diff|refresh>` command (HM-39). `diff`
/// loads the recorded captures, resolves each captured tuple through the
/// real model seam, prints the parity table (or the `--json` report) and
/// exits `1` on a parity regression (A2: CI fails when a previously
/// matching key regresses). `refresh` is the A3 one-command capture: it
/// needs the real `xcodebuild`, refuses honestly without one (the usage
/// code, the corpus A1 verdict pattern) and on macOS writes the stamped
/// captures and shrinks the ratchet.
///
/// # Errors
///
/// [`xtask::error::XtaskError::RepoFile`] when a file cannot be read or
/// written, [`xtask::error::XtaskError::FrontMatter`] when the tuples
/// manifest, a capture or the ratchet does not validate,
/// [`xtask::error::XtaskError::OracleStep`] when a capture or resolution
/// step fails.
fn run_oracle(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let driver = RealDriver::new();
    let mut runner = |request: &hbr_exec::ToolRequest| driver.run(request);
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let Some(flags) = parse_oracle_flags(&args[1..]) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match command {
        "diff" => {
            let captures_dir = flags
                .captures
                .clone()
                .unwrap_or_else(|| root.join(oracle::DEFAULT_CAPTURES_DIR));
            let captures = oracle::load_captures(&captures_dir)?;
            let ratchet_path = flags
                .ratchet
                .clone()
                .unwrap_or_else(|| root.join(oracle::DEFAULT_RATCHET));
            let ratchet = oracle::load_ratchet(&ratchet_path)?;
            let report = oracle::diff(&captures, &ratchet, &mut |capture| {
                oracle::resolve_tuple_settings(root, capture)
            })?;
            if flags.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report.to_json_value())
                        .expect("struct serializes")
                );
            } else {
                print!("{}", oracle::render_report_table(&report));
            }
            if report.parity {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::FAILURE)
            }
        }
        "refresh" => {
            let verdict = oracle::refresh(
                root,
                flags.tuples.as_deref(),
                flags.captures.as_deref(),
                flags.ratchet.as_deref(),
                &mut runner,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            if verdict.refused {
                // The capture needs the real xcodebuild: on this host the
                // command cannot run (the usage code, with the verdict
                // printed as the evidence).
                Ok(ExitCode::from(2))
            } else {
                Ok(ExitCode::SUCCESS)
            }
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

/// Runs one `cargo xtask argv-oracle <diff|refresh>` command (HM-40).
/// `diff` loads the recorded captures, synthesizes the planned
/// invocations through the real seams, prints the conformance table (or
/// the `--json` report) and exits `1` on an unexplained oracle-only flag
/// (A3). `refresh` is the A1 one-command capture: it needs the real
/// `xcodebuild`, refuses honestly without one (the usage code, the
/// corpus A1 verdict pattern) and on macOS writes the stamped captures
/// and shrinks the ratchet.
///
/// # Errors
///
/// [`xtask::error::XtaskError::RepoFile`] when a file cannot be read or
/// written, [`xtask::error::XtaskError::FrontMatter`] when the tuples
/// manifest, a capture or the ratchet does not validate,
/// [`xtask::error::XtaskError::OracleStep`] when a capture or planning
/// step fails.
fn run_argv_oracle(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let driver = RealDriver::new();
    let mut runner = |request: &hbr_exec::ToolRequest| driver.run(request);
    let Some(command) = args.first().map(String::as_str) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let Some(flags) = parse_oracle_flags(&args[1..]) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match command {
        "diff" => {
            let captures_dir = flags
                .captures
                .clone()
                .unwrap_or_else(|| root.join(argv_oracle::DEFAULT_CAPTURES_DIR));
            let captures = argv_oracle::load_captures(&captures_dir)?;
            let ratchet_path = flags
                .ratchet
                .clone()
                .unwrap_or_else(|| root.join(argv_oracle::DEFAULT_RATCHET));
            let ratchet = argv_oracle::load_ratchet(&ratchet_path)?;
            let report = argv_oracle::diff(&captures, &ratchet, &mut |capture| {
                argv_oracle::planned_invocations(root, capture, "oracle-fingerprint")
            })?;
            if flags.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&report.to_json_value())
                        .expect("struct serializes")
                );
            } else {
                print!("{}", argv_oracle::render_report_table(&report));
            }
            if report.conformance {
                Ok(ExitCode::SUCCESS)
            } else {
                Ok(ExitCode::FAILURE)
            }
        }
        "refresh" => {
            let verdict = argv_oracle::refresh(
                root,
                flags.tuples.as_deref(),
                flags.captures.as_deref(),
                flags.ratchet.as_deref(),
                None,
                &mut runner,
            )?;
            println!(
                "{}",
                serde_json::to_string_pretty(&verdict).expect("struct serializes")
            );
            if verdict.refused {
                // The capture needs the real xcodebuild: on this host the
                // command cannot run (the usage code, with the verdict
                // printed as the evidence).
                Ok(ExitCode::from(2))
            } else {
                Ok(ExitCode::SUCCESS)
            }
        }
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}

/// Runs `cargo xtask wwdc-cycle` (HM-128): parses the playbook's
/// `cycle-files` inventory (`docs/playbooks/annual-cycle.md`), probes
/// the SDK version in use through the `RealDriver` seam, reads every
/// listed file's `sdk-stamp` marker, validates the corpus manifest and
/// posts the JSON report next to the human table. Unlike the
/// report-only canary, the annual cycle is a gate: a stale or unstamped
/// inventoried file (or a corpus manifest that does not validate)
/// fails the command — the cycle's one PR is due until every stamp
/// matches the SDK in use (HM-128 A2).
///
/// # Errors
///
/// [`xtask::error::XtaskError::RepoFile`] when the playbook, a listed
/// file or the report directory cannot be written,
/// [`xtask::error::XtaskError::Wwdc`] when the inventory does not parse,
/// a listed file is missing, the version probe fails, a listed file is
/// stale or unstamped, or the corpus manifest does not validate.
fn run_wwdc_cycle(root: &Path) -> Result<ExitCode, xtask::error::XtaskError> {
    let driver = RealDriver::new();
    let plan = wwdc::run(root, &driver, &root.join("build/wwdc-probe"))?;
    print!("{}", plan.render_report_table());
    let report_path = root.join("build/wwdc-cycle-report.json");
    if let Some(parent) = report_path.parent() {
        std::fs::create_dir_all(parent).map_err(|source| xtask::error::XtaskError::RepoFile {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    let report = serde_json::to_vec_pretty(&plan.to_json_value()).map_err(|error| {
        xtask::error::XtaskError::Wwdc {
            check: String::from("report"),
            detail: format!("the cycle report does not serialize: {error}"),
        }
    })?;
    std::fs::write(&report_path, report).map_err(|source| xtask::error::XtaskError::RepoFile {
        path: report_path.clone(),
        source,
    })?;
    println!("cycle report posted to {}", report_path.display());
    match wwdc::check(&plan) {
        Ok(()) => {
            println!(
                "annual cycle green: every inventoried file is adopted for SDK {}.{}",
                plan.sdk_in_use.0, plan.sdk_in_use.1
            );
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            eprintln!("{}", render_human(&error.diagnostic()));
            Ok(ExitCode::FAILURE)
        }
    }
}

/// The parsed `cargo xtask canary` flag set (HM-127): the fresh capture
/// directories and ratchet files the oracles compare, the validated
/// baseline and the report output directory. The defaults are the
/// checked-in `tools/` layout.
struct CanaryFlags {
    settings_captures: Option<PathBuf>,
    argv_captures: Option<PathBuf>,
    settings_ratchet: Option<PathBuf>,
    argv_ratchet: Option<PathBuf>,
    baseline: Option<PathBuf>,
    out: Option<PathBuf>,
    fingerprint: Option<String>,
}

/// Parses the `--settings-captures/--argv-captures/--settings-ratchet/
/// --argv-ratchet/--baseline/--out/--fingerprint` flag pairs; `None` on
/// an unknown or dangling flag (the caller prints the usage line and
/// exits with the usage code).
fn parse_canary_flags(args: &[String]) -> Option<CanaryFlags> {
    let mut flags = CanaryFlags {
        settings_captures: None,
        argv_captures: None,
        settings_ratchet: None,
        argv_ratchet: None,
        baseline: None,
        out: None,
        fingerprint: None,
    };
    let mut index = 0;
    while index < args.len() {
        let value = args.get(index + 1)?;
        match args[index].as_str() {
            "--settings-captures" => flags.settings_captures = Some(PathBuf::from(value)),
            "--argv-captures" => flags.argv_captures = Some(PathBuf::from(value)),
            "--settings-ratchet" => flags.settings_ratchet = Some(PathBuf::from(value)),
            "--argv-ratchet" => flags.argv_ratchet = Some(PathBuf::from(value)),
            "--baseline" => flags.baseline = Some(PathBuf::from(value)),
            "--out" => flags.out = Some(PathBuf::from(value)),
            "--fingerprint" => flags.fingerprint = Some(value.clone()),
            _ => return None,
        }
        index += 2;
    }
    Some(flags)
}

/// Runs `cargo xtask canary` (HM-127 A1): loads the fresh captures and
/// the shrink-only ratchets, runs both real oracle engines plus the
/// SDK-inventory and capability probes over the `RealDriver` seam,
/// posts the drift report (`canary-report.json`/`.md` + the next run's
/// baseline) and prints the human table. Drift is a report, never an
/// exit-code failure — the canary lane never fails the main pipeline;
/// only infra failures (unreadable files, a failed SDK probe, an
/// unwritable report dir) error.
///
/// # Errors
///
/// [`xtask::error::XtaskError::RepoFile`] when a capture/ratchet/baseline
/// file cannot be read, [`xtask::error::XtaskError::FrontMatter`] when a
/// capture or ratchet does not validate, [`xtask::error::XtaskError::Canary`]
/// when an input is missing or the report cannot be posted,
/// [`xtask::error::XtaskError::OracleStep`] when a tuple or TU cannot be
/// resolved through the real seams.
fn run_canary(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let Some(flags) = parse_canary_flags(args) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let Some(out) = flags.out.clone() else {
        eprintln!("usage: cargo xtask canary --baseline FILE --out DIR [capture/ratchet flags]");
        return Ok(ExitCode::from(2));
    };
    let settings_captures_dir = flags
        .settings_captures
        .clone()
        .unwrap_or_else(|| root.join(oracle::DEFAULT_CAPTURES_DIR));
    let settings_captures = oracle::load_captures(&settings_captures_dir)?;
    let argv_captures_dir = flags
        .argv_captures
        .clone()
        .unwrap_or_else(|| root.join(argv_oracle::DEFAULT_CAPTURES_DIR));
    let argv_captures = argv_oracle::load_captures(&argv_captures_dir)?;
    let settings_ratchet_path = flags
        .settings_ratchet
        .clone()
        .unwrap_or_else(|| root.join(oracle::DEFAULT_RATCHET));
    let settings_ratchet = oracle::load_ratchet(&settings_ratchet_path)?;
    let argv_ratchet_path = flags
        .argv_ratchet
        .clone()
        .unwrap_or_else(|| root.join(argv_oracle::DEFAULT_RATCHET));
    let argv_ratchet = argv_oracle::load_ratchet(&argv_ratchet_path)?;
    // The baseline: the previous run's posted `canary-baseline.json`.
    // Without one (the nightly job's first run) the canary bootstraps —
    // the fresh captures' stamps and the probed inventory become the
    // baseline the following run compares against; that first report
    // measures the oracles, the capabilities and the gates, not drift.
    let driver = RealDriver::new();
    let (baseline_stamps, baseline_sdks) = if let Some(baseline_path) = flags.baseline.clone() {
        let text = std::fs::read_to_string(&baseline_path).map_err(|source| {
            xtask::error::XtaskError::RepoFile {
                path: baseline_path.clone(),
                source,
            }
        })?;
        let baseline: canary::Baseline =
            serde_json::from_str(&text).map_err(|error| xtask::error::XtaskError::Canary {
                check: "inputs".to_owned(),
                detail: format!(
                    "the baseline does not parse: {} ({error})",
                    baseline_path.display()
                ),
            })?;
        (baseline.stamps, baseline.sdks)
    } else {
        if settings_captures.is_empty() && argv_captures.is_empty() {
            return Err(xtask::error::XtaskError::Canary {
                check: "inputs".to_owned(),
                detail: format!(
                    "no fresh captures under {} and no --baseline to bootstrap from \
                         (record captures against the newest Xcode first)",
                    settings_captures_dir.display()
                ),
            });
        }
        let inventory = canary::capture_sdk_inventory(&driver, &root.join("build/canary-probe"))?;
        let stamps = settings_captures.first().map_or_else(
            || argv_captures[0].stamps.clone(),
            |capture| capture.stamps.clone(),
        );
        (stamps, inventory)
    };
    let report = canary::run(
        root,
        &driver,
        &root.join("build/canary-probe"),
        &canary::CanaryInputs {
            settings_captures: &settings_captures,
            argv_captures: &argv_captures,
            settings_ratchet: &settings_ratchet,
            argv_ratchet: &argv_ratchet,
            fingerprint: flags.fingerprint.as_deref().unwrap_or("canary"),
            baseline_stamps: &baseline_stamps,
            baseline_sdks: &baseline_sdks,
        },
    )?;
    print!("{}", report.render_report_table());
    let posted = report.post(&out)?;
    println!(
        "drift report posted to {} (exit stays green: report only)",
        posted.display()
    );
    Ok(ExitCode::SUCCESS)
}

/// The parsed `cargo xtask bench` flag set (HM-65): the gate's
/// `--update-baseline` mode, plus the HM-121 flags (`slo --strict` and
/// the bisect's claim argument).
struct BenchFlags {
    /// The subcommand (`claims`, `scenarios`, `gate`, `slo`, `bisect`).
    command: Option<String>,
    /// The gate's `--update-baseline` mode.
    update: bool,
    /// The slo gate's `--strict` mode (the non-blocking verdicts fail).
    strict: bool,
    /// The bisect's claim argument.
    claim: Option<String>,
}

/// Parses the `cargo xtask bench` flag set: one subcommand word, then
/// its flags (`--update-baseline`, `--strict`) or its positional claim
/// (`bisect <claim>`).
fn parse_bench_flags(args: &[String]) -> Option<BenchFlags> {
    let mut flags = BenchFlags {
        command: None,
        update: false,
        strict: false,
        claim: None,
    };
    for arg in args {
        match arg.as_str() {
            "--update-baseline" => flags.update = true,
            "--strict" => flags.strict = true,
            other => {
                if flags.command.is_none() {
                    flags.command = Some(other.to_owned());
                } else if flags.command.as_deref() == Some("bisect") && flags.claim.is_none() {
                    flags.claim = Some(other.to_owned());
                } else {
                    return None;
                }
            }
        }
    }
    Some(flags)
}

/// Runs one `cargo xtask bench <claims|scenarios|gate|slo|bisect>`
/// command (HM-65, HM-121). `claims` validates the CLAIMS file against
/// the ledger (A1, the same engine `docs-check` calls); `scenarios`
/// validates the matrix (A4); `gate` runs the deterministic Linux
/// instruction-count gate (A2): a regressed verdict prints the per-path
/// diagnostics and exits 1, an honest refusal (no valgrind, no baseline)
/// exits 2 with the verdict printed as the evidence. `slo` evaluates
/// the delivered SLO budgets against the ledger (HM-121 A1) and audits
/// the published speedups (A3): an exceeded budget or a speedup
/// violation exits 1. `bisect <claim>` replays the recorded series and
/// names the first commit crossing the budget's ceiling (A2).
///
/// # Errors
///
/// [`xtask::error::XtaskError::BenchStep`] when a validation step fails
/// or the gate runner refuses.
fn run_bench(root: &Path, args: &[String]) -> Result<ExitCode, xtask::error::XtaskError> {
    let Some(flags) = parse_bench_flags(args) else {
        eprintln!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    let update = flags.update;
    match flags.command.as_deref() {
        Some("claims") => {
            let report = bench::bench_claims(root)?;
            println!(
                "bench claims ok: {} claims backed by {} ledger rows",
                report.claims, report.ledger_rows_matched
            );
            Ok(ExitCode::SUCCESS)
        }
        Some("scenarios") => {
            let report = bench::bench_scenarios(root)?;
            println!(
                "bench scenarios ok: {} scenarios x {} apps = {} combos, {} scripted",
                report.scenarios, report.apps, report.combos, report.scripts_present
            );
            Ok(ExitCode::SUCCESS)
        }
        Some("gate") => match bench::bench_gate(root, update) {
            Ok(report) => {
                if update && report.rows.is_empty() {
                    println!(
                        "bench gate ok: baseline re-recorded at {}",
                        hbr_bench::instruction::DEFAULT_BASELINE
                    );
                    return Ok(ExitCode::SUCCESS);
                }
                for row in &report.rows {
                    println!(
                        "bench gate {}: {} baseline {} observed {} (+{:.1}% vs {:.1}%)",
                        if row.verdict == hbr_bench::instruction::Verdict::WithinThreshold {
                            "pass"
                        } else {
                            "REGRESSED"
                        },
                        row.path.name(),
                        row.baseline,
                        row.observed,
                        row.delta_pct,
                        row.threshold_pct,
                    );
                }
                if report.pass() {
                    println!("bench gate ok: all hot paths within threshold");
                    Ok(ExitCode::SUCCESS)
                } else {
                    for row in report
                        .rows
                        .iter()
                        .filter(|row| row.verdict == hbr_bench::instruction::Verdict::Regressed)
                    {
                        eprintln!("{}", render_human(&row.error().diagnostic()));
                    }
                    Ok(ExitCode::FAILURE)
                }
            }
            Err(
                error @ (hbr_bench::BenchError::RunnerUnavailable { .. }
                | hbr_bench::BenchError::BaselineMissing { .. }),
            ) => {
                // The A.11 honest refusal — no measurement runner, no
                // baseline — exits 2 with the verdict as the evidence.
                eprintln!("{}", render_human(&error.diagnostic()));
                Ok(ExitCode::from(2))
            }
            Err(error) => Err(xtask::error::XtaskError::BenchStep {
                step: "gate".to_owned(),
                exit: 1,
                detail: error.to_string(),
            }),
        },
        Some("slo") => match bench::bench_slo(root) {
            Ok(report) => {
                print!("{}", report.render());
                for verdict in report.rows.iter().filter(|row| {
                    row.blocks_ci()
                        || (flags.strict && row.verdict != hbr_bench::slo::SloVerdict::Pass)
                }) {
                    match verdict.error() {
                        Err(error) => {
                            eprintln!("{}", render_human(&error.diagnostic()));
                        }
                        Ok(()) => {
                            eprintln!(
                                "slo {}: {:?} blocks the strict lane",
                                verdict.id, verdict.verdict
                            );
                        }
                    }
                }
                if report.blocks_ci()
                    || (flags.strict
                        && report
                            .rows
                            .iter()
                            .any(|row| row.verdict != hbr_bench::slo::SloVerdict::Pass))
                {
                    Ok(ExitCode::FAILURE)
                } else {
                    println!("bench slo ok: every budget inside its tolerance");
                    Ok(ExitCode::SUCCESS)
                }
            }
            Err(
                error @ (hbr_bench::BenchError::SloInvalid { .. }
                | hbr_bench::BenchError::LedgerInvalid { .. }),
            ) => {
                // The A.11 honest refusal — no usable budget file or
                // ledger — exits 2 with the diagnostic as the evidence.
                eprintln!("{}", render_human(&error.diagnostic()));
                Ok(ExitCode::from(2))
            }
            Err(error) => Err(xtask::error::XtaskError::BenchStep {
                step: "slo".to_owned(),
                exit: 1,
                detail: error.to_string(),
            }),
        },
        Some("bisect") => match flags.claim.as_deref() {
            None => {
                eprintln!("{USAGE}");
                Ok(ExitCode::from(2))
            }
            Some(claim) => match bench::bench_bisect(root, claim) {
                Ok(outcome) => {
                    print!("{}", outcome.render());
                    Ok(ExitCode::SUCCESS)
                }
                Err(
                    error @ (hbr_bench::BenchError::SloUnmeasured { .. }
                    | hbr_bench::BenchError::BisectSeriesInvalid { .. }
                    | hbr_bench::BenchError::LedgerInvalid { .. }),
                ) => {
                    eprintln!("{}", render_human(&error.diagnostic()));
                    Ok(ExitCode::from(2))
                }
                Err(error) => Err(xtask::error::XtaskError::BenchStep {
                    step: "bisect".to_owned(),
                    exit: 1,
                    detail: error.to_string(),
                }),
            },
        },
        _ => {
            eprintln!("{USAGE}");
            Ok(ExitCode::from(2))
        }
    }
}
