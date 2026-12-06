//! The CI-gates runner (`cargo xtask gates`, HM-03 A2).
//!
//! The ordered G0-G7 list mirrors the CI workflow exactly: the parity test
//! in `xtask/tests/gates.rs` asserts every gate command line appears verbatim
//! in `.github/workflows/ci.yml`. The runner stops at the first failing gate
//! and exits non-zero (A2), so a session never merges red.

use std::path::Path;
use std::process::Command;

use crate::error::{XtaskError, XtaskResult, io_repo};

/// One gate: a program, its arguments and the environment it needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gate {
    /// Stable gate id (`G0`..`G7`, ROADMAP section A.12).
    pub id: &'static str,
    /// Program to spawn (always `cargo`).
    pub program: &'static str,
    /// Arguments passed to the program (`+1.90` first for the MSRV gate).
    pub args: Vec<String>,
    /// Extra environment variables set for the command.
    pub env: Vec<(String, String)>,
}

impl Gate {
    /// The command as CI spells it in the workflow `run:` line.
    #[must_use]
    pub fn command_line(&self) -> String {
        let mut line = String::from(self.program);
        for arg in &self.args {
            line.push(' ');
            line.push_str(arg);
        }
        line
    }
}

/// The MSRV gate toolchain, derived from the workspace `rust-version`.
fn msrv_toolchain_arg(msrv: &str) -> String {
    format!("+{msrv}")
}

fn strs(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

/// The ordered G0-G7 gate list (ROADMAP section A.12), with the MSRV gate
/// pinned to the workspace `rust-version`.
#[must_use]
pub fn gates(msrv: &str) -> Vec<Gate> {
    let msrv_arg = msrv_toolchain_arg(msrv);
    vec![
        Gate {
            id: "G0",
            program: "cargo",
            args: strs(&["fmt", "--all", "--check"]),
            env: Vec::new(),
        },
        Gate {
            id: "G1",
            program: "cargo",
            args: strs(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--all-features",
                "--",
                "-D",
                "warnings",
                "-W",
                "clippy::pedantic",
            ]),
            env: Vec::new(),
        },
        Gate {
            id: "G2",
            program: "cargo",
            args: strs(&["test", "--workspace", "--all-features"]),
            env: Vec::new(),
        },
        Gate {
            id: "G3",
            program: "cargo",
            args: strs(&["test", "--workspace", "--benches"]),
            env: Vec::new(),
        },
        Gate {
            id: "G4",
            program: "cargo",
            args: strs(&["deny", "check", "licenses", "bans"]),
            env: Vec::new(),
        },
        Gate {
            id: "G5",
            program: "cargo",
            args: strs(&["test", "--workspace", "--all-features", "r0"]),
            env: Vec::new(),
        },
        Gate {
            id: "G6",
            program: "cargo",
            args: strs(&["doc", "--workspace", "--no-deps"]),
            env: vec![("RUSTDOCFLAGS".to_owned(), "-D warnings".to_owned())],
        },
        Gate {
            id: "G7",
            program: "cargo",
            args: vec![
                msrv_arg,
                "check".to_owned(),
                "--workspace".to_owned(),
                "--all-targets".to_owned(),
            ],
            env: Vec::new(),
        },
    ]
}

/// Reads the workspace `rust-version` from the root `Cargo.toml` so the MSRV
/// gate cannot drift from the claimed MSRV.
///
/// # Errors
///
/// [`XtaskError::RepoFile`] when the manifest is unreadable,
/// [`XtaskError::FrontMatter`] (a manifest-field analogue) when
/// `rust-version` is absent.
pub fn workspace_msrv(repo_root: &Path) -> XtaskResult<String> {
    let manifest_path = repo_root.join("Cargo.toml");
    let manifest = fs_read(&manifest_path)?;
    for line in manifest.lines() {
        if let Some(rest) = line.trim().strip_prefix("rust-version") {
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
        detail: "workspace rust-version is missing".to_owned(),
    })
}

fn fs_read(path: &Path) -> XtaskResult<String> {
    std::fs::read_to_string(path).map_err(|e| io_repo(path, e))
}

/// Runs every gate in order through `runner`, stopping at the first failure
/// (HM-03 A2). The runner returns the command exit status.
///
/// # Errors
///
/// [`XtaskError::GateFailed`] with the failing gate id and status,
/// [`XtaskError::RepoFile`] when the workspace MSRV cannot be read.
pub fn run_gates(repo_root: &Path, runner: &mut dyn FnMut(&Gate) -> i32) -> XtaskResult<()> {
    let msrv = workspace_msrv(repo_root)?;
    for gate in gates(&msrv) {
        let exit = runner(&gate);
        if exit != 0 {
            return Err(XtaskError::GateFailed {
                gate: gate.id,
                exit,
            });
        }
    }
    Ok(())
}

/// The default runner: spawns each gate in `repo_root`, streams its output
/// and prints the gate header as it runs.
///
/// # Errors
///
/// [`XtaskError::GateFailed`] at the first non-zero gate;
/// [`XtaskError::RepoFile`] when the workspace MSRV cannot be read.
pub fn run_gates_default(repo_root: &Path) -> XtaskResult<()> {
    run_gates(repo_root, &mut |gate: &Gate| {
        println!("== {} == {}", gate.id, gate.command_line());
        let mut command = Command::new(gate.program);
        command.current_dir(repo_root);
        for arg in &gate.args {
            command.arg(arg);
        }
        for (key, value) in &gate.env {
            command.env(key, value);
        }
        let status = command.status();
        match status {
            Ok(status) => status.code().unwrap_or(1),
            Err(error) => {
                eprintln!("gate {} could not spawn: {error}", gate.id);
                127
            }
        }
    })
    .map(|()| {
        println!("all gates green");
    })
}
