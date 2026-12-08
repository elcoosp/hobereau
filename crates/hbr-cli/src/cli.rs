//! The A.11 CLI surface (HM-30): `hobereau doctor | plan | build | clean |
//! cache` with the global flags `--repo`, `--json`, `--dry-run`, `--jobs`,
//! `--linker`, `--verify-cas`, `--verbose`, exit codes `0/1/2` and one
//! final JSON object on stdout with `--json`. The surface grows only
//! additively (A.11; verify/why/graph/diff/explain land with HM-31+).

use std::collections::BTreeMap;
use std::io::Write as IoWrite;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use hbr_exec::{RealDriver, RecordingDriver, ToolDriver};
use hbr_link::BackendConfig;

use crate::config;
use crate::error::{CliError, CliResult};
use crate::pipeline::{self, Pipeline};

/// The `hobereau` command line (A.11).
#[derive(Parser)]
#[command(
    name = "hobereau",
    version,
    about = "The Rust-native build orchestrator for Apple platforms"
)]
pub struct Cli {
    /// The subcommand to run.
    #[command(subcommand)]
    command: Command,
    /// The worktree root (A.11 global flags).
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    /// One final JSON object per command on stdout (A.11).
    #[arg(long, global = true)]
    json: bool,
    /// Emit the plan instead of building (`build --dry-run`).
    #[arg(long, global = true)]
    dry_run: bool,
    /// Bounded scheduler concurrency; 0 means `num_cpus` (A.11).
    #[arg(long, global = true, value_name = "N")]
    jobs: Option<usize>,
    /// The §5.5 backend policy: auto | peregrine | ld64 (A.11).
    #[arg(long, global = true, value_name = "BACKEND")]
    linker: Option<String>,
    /// Re-execute cache-hit actions and compare digests (§5.2).
    #[arg(long, global = true)]
    verify_cas: Option<bool>,
    /// Print every tool invocation's deterministic record (the
    /// `RecordingDriver` log) to stderr after the command runs.
    #[arg(long, global = true)]
    verbose: bool,
}

/// The phase-1 command set (A.11 v0.1 subset — HM-30's goal surface).
#[derive(Subcommand)]
enum Command {
    /// Probe the toolchain and report per-check diagnostics.
    Doctor,
    /// Emit the deterministic plan dump (compile, link, bundle).
    Plan,
    /// Compile, link and assemble the project.
    Build,
    /// Remove `<repo>/build` and `<repo>/.hobereau`.
    Clean,
    /// Inspect and maintain the global content-addressed cache.
    Cache {
        /// The cache operation.
        #[command(subcommand)]
        command: CacheCommand,
    },
}

/// The `cache` subcommands (HM-10's stats/gc/verify APIs at the CLI level).
#[derive(Subcommand, Debug, Clone, Copy)]
pub enum CacheCommand {
    /// The store's blob count and byte total.
    Stats,
    /// Sweep blobs no repo state or action-cache manifest references.
    Gc,
    /// Re-hash every referenced content blob; mismatches are quarantined.
    Verify,
}

/// Runs one argv slice against the A.11 surface and returns the exit code
/// (`0` ok, `1` failure, `2` usage). `driver` overrides the §5.4 seam for
/// tests; `env` overrides the process env the same way. Human output goes
/// to stderr; `--json` prints the one final JSON object to stdout.
///
/// # Errors
///
/// [`CliError::Usage`] for flag values the A.11 surface rejects before the
/// pipeline runs; pipeline errors ride through unchanged.
pub fn run_argv(
    argv: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<i32> {
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    run_argv_with_output(argv, driver, env, &mut out, &mut err)
}

/// [`run_argv`] with injectable output streams: the same surface, exit
/// codes and JSON contract, with stdout/stderr captured by the caller
/// (the T2 goldens and the A3 pin assert on them).
///
/// # Errors
///
/// [`CliError::Usage`] as in [`run_argv`].
pub fn run_argv_with_output(
    argv: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
    out: &mut dyn IoWrite,
    err: &mut dyn IoWrite,
) -> CliResult<i32> {
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(clap_error) => {
            // clap maps usage errors to 2 and help/version to 0 (A.11);
            // help/version render on stdout, usage errors on stderr.
            let rendered = clap_error.render().to_string();
            if clap_error.use_stderr() {
                let _ = writeln!(err, "{rendered}");
            } else {
                let _ = writeln!(out, "{rendered}");
            }
            return Ok(clap_error.exit_code());
        }
    };
    // The --linker flag is usage-level (exit 2) before the config stage
    // resolves: the value must be one of auto | peregrine | ld64. The
    // error maps to its exit code here, not through `?` — usage errors
    // are command outcomes, not aborts.
    if let Some(value) = cli.linker.as_deref()
        && value.parse::<BackendConfig>().is_err()
    {
        let error = CliError::Usage {
            detail: format!("--linker {value:?} is not one of auto | peregrine | ld64"),
        };
        let _ = writeln!(err, "{}", error.diagnostic().message());
        return Ok(error.exit_code());
    }
    let (pipeline, recording) = match pipeline_from(&cli, driver, env) {
        Ok(pair) => pair,
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            return Ok(error.exit_code());
        }
    };
    let result = match cli.command {
        Command::Doctor => pipeline::doctor(&pipeline),
        Command::Plan => pipeline::plan(&pipeline),
        Command::Build if cli.dry_run => pipeline::plan(&pipeline),
        Command::Build => pipeline::build(&pipeline),
        Command::Clean => pipeline::clean(&pipeline),
        Command::Cache {
            command: CacheCommand::Stats,
        } => pipeline::cache_stats(&pipeline),
        Command::Cache {
            command: CacheCommand::Gc,
        } => pipeline::cache_gc(&pipeline),
        Command::Cache {
            command: CacheCommand::Verify,
        } => pipeline::cache_verify(&pipeline),
    };
    // The progress buffer drains to stderr first, then --verbose echoes
    // the RecordingDriver's deterministic log (one NDJSON line per
    // invocation) — empty on a no-change rebuild.
    if let Some(buffer) = &pipeline.progress
        && let Ok(guard) = buffer.lock()
    {
        let _ = err.write_all(&guard);
    }
    if let Some(recording) = &recording {
        let log = recording.log_bytes();
        if !log.is_empty() {
            let _ = err.write_all(&log);
        }
    }
    match result {
        Ok(value) => {
            if cli.json {
                let _ = writeln!(out, "{value}");
            } else {
                let _ = writeln!(err, "{value}");
            }
            Ok(0)
        }
        Err(error) => {
            let _ = writeln!(err, "{}", error.diagnostic().message());
            Ok(error.exit_code())
        }
    }
}

/// Assembles the [`Pipeline`] from the parsed CLI: the layered config
/// resolution (defaults < user config < `hobereau.toml` <
/// `hobereau.local.toml` < `HBR_*` env < CLI flags) feeds jobs, backend,
/// cache dir and verify flag; `--verbose` wraps the driver in a
/// [`RecordingDriver`].
///
/// # Errors
///
/// The config stage's errors (`HBR-0901` for an unparseable layer,
/// `HBR-0902` for an unusable `cache.dir`).
fn pipeline_from(
    cli: &Cli,
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<(Pipeline, Option<Arc<RecordingDriver>>)> {
    let env: BTreeMap<String, String> = env.cloned().unwrap_or_else(|| std::env::vars().collect());
    let root = cli.repo.clone().unwrap_or_else(|| PathBuf::from("."));
    let mut overrides = BTreeMap::new();
    if let Some(jobs) = cli.jobs {
        overrides.insert("build.jobs".to_owned(), jobs.to_string());
    }
    if let Some(value) = cli.linker.as_deref() {
        overrides.insert("link.backend".to_owned(), value.to_owned());
    }
    if cli.verify_cas == Some(true) {
        overrides.insert("cache.verify".to_owned(), "true".to_owned());
    }
    let resolved = config::resolve(&root, &env, &overrides)?;
    let base: Arc<dyn ToolDriver> = driver.unwrap_or_else(|| Arc::new(RealDriver::new()));
    let recording = cli
        .verbose
        .then(|| Arc::new(RecordingDriver::new(Arc::clone(&base))));
    let driver: Arc<dyn ToolDriver> = match &recording {
        Some(recording) => Arc::clone(recording) as Arc<dyn ToolDriver>,
        None => base,
    };
    Ok((
        Pipeline {
            root,
            driver,
            env,
            jobs: resolved.jobs,
            cache_dir: resolved.cache_dir,
            backend: resolved.backend,
            verify_cas: resolved.verify_cas,
            progress: Some(Arc::new(std::sync::Mutex::new(Vec::new()))),
        },
        recording,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hbr_fixtures::FakeDriver;

    #[test]
    fn usage_errors_exit_two_and_ok_exit_zero() {
        assert_eq!(
            run_argv(&["hobereau", "frobnicate"], None, None).expect("parses"),
            2,
            "unknown subcommands are usage errors (A3)"
        );
        assert_eq!(
            run_argv(
                &["hobereau", "build", "--linker", "warp"],
                Some(Arc::new(FakeDriver::new(Vec::new()))),
                None,
            )
            .expect("parses"),
            2,
            "an unknown --linker value is a usage error (A3)"
        );
        assert_eq!(
            run_argv(&["hobereau", "--version"], None, None).expect("parses"),
            0,
            "help and version exit 0"
        );
    }

    #[test]
    fn json_output_lands_on_stdout_and_errors_on_stderr() {
        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code = run_argv_with_output(&["hobereau", "--version"], None, None, &mut out, &mut err)
            .expect("parses");
        assert_eq!(code, 0);
        assert!(!out.is_empty(), "help/version render on stdout");
        assert!(err.is_empty(), "nothing leaks to stderr");

        let mut out: Vec<u8> = Vec::new();
        let mut err: Vec<u8> = Vec::new();
        let code =
            run_argv_with_output(&["hobereau", "frobnicate"], None, None, &mut out, &mut err)
                .expect("parses");
        assert_eq!(code, 2);
        assert!(!err.is_empty(), "usage errors render on stderr");
        assert!(out.is_empty(), "nothing leaks to stdout");
    }
}
