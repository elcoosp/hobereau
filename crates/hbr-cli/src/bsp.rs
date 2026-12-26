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
/// configuration `Debug` and the probed SDK; on startup the command lands
/// the workspace's `buildServer.json` and `.bsp/hobereau.json` discovery
/// files (an existing client-owned file is left untouched), then serves
/// over the opened session.
///
/// # Errors
///
/// [`CliError::Failure`] when the workspace does not lower (the typed
/// `HBR-2101` refusal) or a missing discovery file cannot be written
/// (`HBR-2106`) — the transport itself reports through the exit code.
pub fn bsp_command(root: &Path, env: &BTreeMap<String, String>) -> CliResult<i32> {
    let mut session = open_session(root, env)?;
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    Ok(hbr_bsp::serve_session(
        &mut session,
        &mut reader,
        &mut writer,
    ))
}

/// Opens the BSP session and lands the discovery files the editor reads;
/// the workspace refusal (HBR-2101) precedes any write so a bad root is
/// never mutated with discovery files.
fn open_session(root: &Path, env: &BTreeMap<String, String>) -> CliResult<hbr_bsp::BspSession> {
    let config = serve_config(root, env);
    let session = hbr_bsp::BspSession::open(&config)
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    hbr_bsp::write_discovery(&config.workspace_root, env!("CARGO_PKG_VERSION"))
        .map_err(|error| CliError::Failure(error.diagnostic()))?;
    Ok(session)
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

#[cfg(test)]
mod tests {
    use super::*;

    fn copy_tree(source: &Path, destination: &Path) {
        let mut stack = vec![source.to_path_buf()];
        let mut entries = Vec::new();
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).expect("read dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    stack.push(path.clone());
                }
                entries.push(path);
            }
        }
        for entry in entries {
            let relative = entry.strip_prefix(source).expect("in-tree path");
            let target = destination.join(relative);
            if entry.is_dir() {
                std::fs::create_dir_all(&target).expect("mkdir");
            } else {
                if let Some(parent) = target.parent() {
                    std::fs::create_dir_all(parent).expect("mkdir parents");
                }
                std::fs::copy(&entry, &target).expect("copy file");
            }
        }
    }

    fn sample_root(tag: &str) -> std::path::PathBuf {
        let manifest = env!("CARGO_MANIFEST_DIR");
        let source = Path::new(manifest).join("../../examples/hello-macos");
        let root = std::env::temp_dir().join(format!("hm106-cli-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir root");
        copy_tree(&source, &root);
        root
    }

    /// `hobereau bsp` startup lands both discovery files and never
    /// clobbers a client-owned `buildServer.json`.
    #[test]
    fn bsp_startup_lands_discovery_and_preserves_client_files() {
        let root = sample_root("discovery");
        let env = BTreeMap::new();
        let session = open_session(&root, &env).expect("sample opens");
        let canonical = session.config().workspace_root.clone();
        let build_server = canonical.join("buildServer.json");
        let dot_bsp = canonical.join(".bsp").join("hobereau.json");
        assert!(build_server.is_file(), "buildServer.json lands on startup");
        assert!(dot_bsp.is_file(), ".bsp/hobereau.json lands on startup");
        let document: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&build_server).expect("reads"))
                .expect("parses");
        assert_eq!(document["argv"][0], "hobereau");
        assert_eq!(document["argv"][1], "bsp");

        let client_owned = br#"{"name":"client","argv":["./custom"]}"#;
        std::fs::write(&build_server, client_owned).expect("seed client file");
        open_session(&root, &env).expect("reopens");
        assert_eq!(
            std::fs::read(&build_server).expect("reads"),
            client_owned,
            "a client-owned discovery file is preserved byte-for-byte"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A root that carries no importable project refuses typed (HBR-2101)
    /// and never receives discovery files.
    #[test]
    fn bsp_startup_refuses_invalid_root_before_writing() {
        let root = std::env::temp_dir().join(format!("hm106-cli-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let error = open_session(&root, &BTreeMap::new()).expect_err("empty root refused");
        assert!(
            !root.join("buildServer.json").exists(),
            "discovery never lands under a refused root"
        );
        assert!(error.diagnostic().message().contains("importable project"));
        let _ = std::fs::remove_dir_all(&root);
    }
}
