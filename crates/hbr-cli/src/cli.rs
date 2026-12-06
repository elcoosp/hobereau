//! The §7 CLI surface: `hobereau doctor | plan | build | link | verify |
//! clean` with the global flags `--repo`, `--json`, `--dry-run`, `--jobs`,
//! `--linker`, `--verify-cas`, exit codes `0/1/2` and one final JSON
//! object per command (§12 HM-12 A4). The append-only §7 surface grows
//! only additively.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use clap::{Parser, Subcommand};
use hbr_link::BackendConfig;
use hbr_toolchain::{RealDriver, ToolDriver};

use crate::error::{CliError, CliResult};
use crate::pipeline::{self, Pipeline};

/// The `hobereau` command line (§7).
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
    /// The worktree root (§7 global flags).
    #[arg(long, global = true, value_name = "PATH")]
    repo: Option<PathBuf>,
    /// One final JSON object per command (§7).
    #[arg(long, global = true)]
    json: bool,
    /// Emit the plan instead of building (§7, `build --dry-run`).
    #[arg(long, global = true)]
    dry_run: bool,
    /// Bounded scheduler concurrency; 0 means `num_cpus` (§7).
    #[arg(long, global = true, value_name = "N")]
    jobs: Option<usize>,
    /// The §5.5 backend policy: auto | peregrine | ld64 (§7).
    #[arg(long, global = true, value_name = "BACKEND")]
    linker: Option<String>,
    /// Re-execute cache-hit actions and compare digests (§5.2).
    #[arg(long, global = true)]
    verify_cas: bool,
}

/// The phase-1 command set (§7: exact surface — nothing else).
#[derive(Subcommand)]
enum Command {
    /// Probe the toolchain and report per-check diagnostics.
    Doctor,
    /// Emit the deterministic plan dump.
    Plan,
    /// Compile, link and assemble the project.
    Build,
    /// Run the link stage only.
    Link,
    /// Prove cross-root byte identity of the final binary (R0).
    Verify,
    /// Remove `<repo>/build` and `<repo>/.hobereau`.
    Clean,
}

/// Runs one argv slice against the §7 surface and returns the exit code
/// (`0` ok, `1` failure, `2` usage — A4). `driver` overrides the §5.4
/// seam for tests; `env` overrides the process env the same way. Human
/// diagnostics go to stderr; `--json` prints the one final JSON object.
///
/// # Errors
///
/// [`CliError::Usage`] for flag values the §7 surface rejects before the
/// pipeline runs; pipeline errors ride through unchanged.
pub fn run_argv(
    argv: &[&str],
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<i32> {
    let cli = match Cli::try_parse_from(argv) {
        Ok(cli) => cli,
        Err(clap_error) => {
            // clap maps usage errors to 2 and help/version to 0 (A4).
            let _ = clap_error.print();
            return Ok(clap_error.exit_code());
        }
    };
    let pipeline = match pipeline_from(&cli, driver, env) {
        Ok(pipeline) => pipeline,
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            return Ok(error.exit_code());
        }
    };
    let result = match cli.command {
        Command::Doctor => pipeline::doctor(&pipeline),
        Command::Plan => pipeline::plan(&pipeline),
        Command::Build if cli.dry_run => pipeline::plan(&pipeline),
        Command::Build => pipeline::build(&pipeline),
        Command::Link => pipeline::link_cmd(&pipeline),
        Command::Verify => pipeline::verify(&pipeline),
        Command::Clean => pipeline::clean(&pipeline),
    };
    match result {
        Ok(value) => {
            if cli.json {
                println!("{value}");
            } else {
                eprintln!("{value}");
            }
            Ok(0)
        }
        Err(error) => {
            eprintln!("{}", error.diagnostic().message());
            Ok(error.exit_code())
        }
    }
}

/// Assembles the [`Pipeline`] from the parsed CLI: driver, env, cache dir
/// (§7 `HBR_CACHE_DIR` → `~/.cache/hobereau`) and backend.
fn pipeline_from(
    cli: &Cli,
    driver: Option<Arc<dyn ToolDriver>>,
    env: Option<&BTreeMap<String, String>>,
) -> CliResult<Pipeline> {
    let env: BTreeMap<String, String> = env.cloned().unwrap_or_else(|| std::env::vars().collect());
    let backend = match cli.linker.as_deref() {
        None => BackendConfig::Auto,
        Some(value) => value.parse().map_err(|_| CliError::Usage {
            detail: format!("--linker {value:?} is not one of auto | peregrine | ld64"),
        })?,
    };
    let cache_dir = env
        .get("HBR_CACHE_DIR")
        .map_or_else(dirs_default, PathBuf::from);
    Ok(Pipeline {
        root: cli.repo.clone().unwrap_or_else(|| PathBuf::from(".")),
        driver: driver.unwrap_or_else(|| Arc::new(RealDriver::new())),
        env,
        jobs: cli.jobs.unwrap_or(0),
        cache_dir,
        backend,
        verify_cas: cli.verify_cas,
    })
}

/// The §7 cache default: `~/.cache/hobereau`.
fn dirs_default() -> PathBuf {
    std::env::var_os("HOME").map_or_else(
        || PathBuf::from(".cache/hobereau"),
        |home| PathBuf::from(home).join(".cache/hobereau"),
    )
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
            "unknown subcommands are usage errors (A4)"
        );
        assert_eq!(
            run_argv(
                &["hobereau", "build", "--linker", "warp"],
                Some(Arc::new(FakeDriver::new(Vec::new()))),
                None,
            )
            .expect("parses"),
            2,
            "an unknown --linker value is a usage error (A4)"
        );
        assert_eq!(
            run_argv(&["hobereau", "--version"], None, None).expect("parses"),
            0,
            "help and version exit 0"
        );
    }
}
