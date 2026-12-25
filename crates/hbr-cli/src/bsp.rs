//! The `bsp` and `compdb` command surfaces (HM-106): the Build Server
//! Protocol server over stdio (the process a BSP client spawns through
//! the discovery files) and the `compile_commands.json` export for
//! clangd. Both ride the real `hbr-bsp` session — the lowered workspace,
//! the real settings stack, the real argv factories — and never a mirror.

use std::collections::BTreeMap;
use std::path::Path;

use hbr_bsp::BspSessionConfig;
use hbr_bsp::session::SessionPlatform;

use crate::error::{CliError, CliResult};

/// The `bsp` command: serve BSP over stdio until `exit`/`shutdown`. The
/// workspace root is the `--repo` value (or the current directory), the
/// configuration `Debug` and the SDK root unset — the planning stack
/// plans SDK-less (`@sdk` stays visible in the argv until a probed SDK
/// rides), and `buildTarget/compile` rides the real daemon seam.
///
/// # Errors
///
/// [`CliError::Failure`] when the workspace does not lower (the typed
/// `HBR-2101` refusal) — the transport itself reports through the exit
/// code.
pub fn bsp_command(root: &Path, env: &BTreeMap<String, String>) -> CliResult<i32> {
    let config = serve_config(root, env);
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    hbr_bsp::serve_stdio(&config, &mut reader, &mut writer)
        .map_err(|error| CliError::Failure(error.diagnostic()))
}

/// The `compdb` command: export the compilation database for clangd
/// (HM-106 A4) over the real target table, validate it, write it
/// atomically. The default landing path is `build/compile_commands.json`
/// under the root; the report is the `compdb-report-v1` object.
///
/// # Errors
///
/// [`CliError::Failure`] when the workspace does not lower, a TU's
/// synthesis refuses, the database fails validation or the write fails.
pub fn compdb_command(
    root: &Path,
    out: Option<&Path>,
    env: &BTreeMap<String, String>,
) -> CliResult<serde_json::Value> {
    let config = serve_config(root, env);
    let entries =
        hbr_bsp::export_compdb(&config).map_err(|error| CliError::Failure(error.diagnostic()))?;
    let count = entries.len();
    let path = out.map_or_else(
        || root.join("build/compile_commands.json"),
        Path::to_path_buf,
    );
    let written = hbr_bsp::write_compdb(&config, &path)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok(serde_json::json!({
        "schema": "compdb-report-v1",
        "written": written.to_string_lossy(),
        "entries": count,
    }))
}

/// The serve configuration the two commands share: the root from `--repo`
/// (canonicalized), the `Debug` configuration, the serve environment
/// verbatim (execution data only — nothing here is keyed).
fn serve_config(root: &Path, env: &BTreeMap<String, String>) -> BspSessionConfig {
    let root = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    // The probe resolves the macOS SDK the editors' answers must carry:
    // sourcekitd refuses an argv without `-sdk` (no standard library).
    let sdk_root = hbr_toolchain::probe(env, &hbr_exec::RealDriver::new())
        .ok()
        .and_then(|layout| layout.sdk_root);
    BspSessionConfig {
        workspace_root: root,
        configuration: String::from("Debug"),
        sdk_root,
        derived_root: None,
        toolchain_fingerprint: String::from("cli-serve"),
        platform: SessionPlatform::MacOs,
        socket_dir: None,
        env: env.clone(),
    }
}
