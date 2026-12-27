//! Swift macros and compiler plugins (HM-44): the host-platform macro
//! executable action, the fail-closed `[macros]` trust policy, the
//! dependent edge (`-load-plugin-executable`), and the toolchain-provided
//! plugin discovery (A.13/D11: macros are deny-by-default).
//!
//! A macro target builds a **host** executable: the synthesized argv
//! carries `-emit-executable`, `-parse-as-library` and swiftc's two macro
//! import prohibitions (`-disable-implicit-concurrency-module-import`,
//! `-disable-implicit-string-processing-modules`), never a deployment
//! triple or SDK (the host identity rides the toolchain fingerprint —
//! §5.2: the executable runs on the machine the toolchain runs on). The
//! action keys in the A.6 `plugin` domain over the R0 host-tool contract
//! (ADR-0019): repo-relative argv, both prefix maps, a deterministic
//! output path, no wall clock — and dependents carry the macro action's
//! KEY, never the binary's bytes, so the forum-reported `LC_UUID` /
//! ad-hoc-signature drift cannot poison any key.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ArgToken, Domain, KeyRewriter};
use hbr_diag::Diagnostic;
use hbr_exec::{EnvPolicy, ToolDriver, ToolRequest};
use hbr_fs::PathToken;
use hbr_graph::{Action, ActionId, ActionKind, ActionOutput, ExecCtx};
use hbr_toolchain::ToolchainLayout;

use crate::actions::{CompileConfig, base_settings, digest_input};
use crate::error::{CompileError, CompileResult};
use crate::swift::language_mode;

/// One macro target's host-platform compile plan: pure data — see
/// [`macro_executable_action`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroUnit {
    /// The package the macro target belongs to; the trust policy names
    /// packages (`[macros] trusted`).
    pub package: String,
    /// The macro module name (`-module-name`).
    pub module_name: String,
    /// Every source of the macro target, repo-relative.
    pub sources: Vec<String>,
    /// The expanded build settings the argv synthesizes from
    /// (`SWIFT_VERSION`, `OTHER_SWIFT_FLAGS`).
    pub settings: BTreeMap<String, String>,
}

/// The `[macros]` trust policy (HM-44 A3): the set of package names whose
/// macro targets may build and load as compiler plugins. Parsed from the
/// real `hbr-model` manifest — `hobereau.toml`'s `[macros] trusted` list;
/// an empty policy (the default) denies every macro package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacroTrust {
    trusted: BTreeSet<String>,
}

impl MacroTrust {
    /// A policy from an explicit package-name list.
    #[must_use]
    pub fn from_list(names: impl IntoIterator<Item = impl Into<String>>) -> Self {
        MacroTrust {
            trusted: names.into_iter().map(Into::into).collect(),
        }
    }

    /// A policy from the parsed manifest (`[macros] trusted`); an absent
    /// section yields the deny-all default.
    #[must_use]
    pub fn from_manifest(manifest: &hbr_model::Manifest) -> Self {
        MacroTrust::from_list(manifest.macros.trusted.iter().cloned())
    }

    /// Whether `package` may build and load macro plugins.
    #[must_use]
    pub fn is_trusted(&self, package: &str) -> bool {
        self.trusted.contains(package)
    }
}

/// The macro executable action (`HBR` domain `plugin`, HM-44): invokes the
/// synthesized `swiftc -emit-executable` host argv and emits the plugin
/// executable's bytes.
#[derive(Clone)]
pub struct MacroAction {
    id: ActionId,
    key: hbr_cas::ActionKey,
    argv: Vec<String>,
    normalized: Vec<ArgToken>,
    env_path: String,
    root: PathBuf,
    out_path: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl MacroAction {
    /// The invocation argv (`argv[0]` names the tool).
    #[must_use]
    pub fn argv(&self) -> &[String] {
        &self.argv
    }

    /// The key's normalized argv: every path rewritten to `@repo` tokens —
    /// the checkout path appears nowhere in this rendering (R0, ADR-0019).
    #[must_use]
    pub fn normalized_argv(&self) -> Vec<String> {
        self.normalized.iter().map(render_token).collect()
    }
}

/// Renders one typed argv token (the rewriter only produces literals and
/// path tokens; shared with [`crate::actions`]).
fn render_token(token: &ArgToken) -> String {
    match token {
        ArgToken::Lit(text) => text.clone(),
        ArgToken::Path(path) => path.as_str().to_owned(),
        ArgToken::Cas(digest) => digest.to_string(),
        ArgToken::OutputSlot(slot) => slot.to_string(),
    }
}

/// Builds one macro executable action (HM-44 A1/A2). The argv is the
/// host-platform synthesis: `swiftc -emit-executable -module-name <name>
/// -parse-as-library -disable-implicit-concurrency-module-import
/// -disable-implicit-string-processing-modules -swift-version <mode>`
/// plus the settings' `OTHER_SWIFT_FLAGS` verbatim, both prefix maps, the
/// deterministic output `build/macros/<name>/<name>` and the sources —
/// no `-target`, no `-sdk`, no module-cache redirect (a host tool). The
/// key rides the A.6 `plugin` domain: source digests as typed inputs, the
/// package and module identity plus the expanded language mode as
/// settings. Untrusted packages refuse before any action exists (A3,
/// `HBR-3101`).
///
/// # Errors
///
/// [`CompileError::MacroPackageUntrusted`] (`HBR-3101`) when the unit's
/// package is outside [`MacroTrust`];
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for
/// [`crate::clang_action`].
///
/// # Panics
///
/// Only if `ActionId::new` rejects the `macro:<module>` id, which cannot
/// happen: the id prefix guarantees it is non-empty.
pub fn macro_executable_action(
    config: &CompileConfig,
    unit: &MacroUnit,
    trust: &MacroTrust,
) -> CompileResult<MacroAction> {
    if !trust.is_trusted(&unit.package) {
        return Err(CompileError::MacroPackageUntrusted {
            package: unit.package.clone(),
        });
    }
    let root = &config.root;
    let mut inputs = std::collections::BTreeMap::new();
    for source in &unit.sources {
        let token = PathToken::new(source).map_err(|_| CompileError::DepPathOutside {
            path: source.clone(),
        })?;
        let digest = digest_input(root, &token)?;
        inputs.insert(token, digest);
    }
    let mode = language_mode(&unit.settings)?;
    let out_rel = format!("build/macros/{}/{}", unit.module_name, unit.module_name);

    let mut argv = vec![
        "swiftc".to_owned(),
        // The host executable emit; swiftc's macro build shape (SwiftPM's
        // macro build plan: a library-syntax source set linked as a host
        // tool with the implicit module imports macro hosts must not get).
        "-emit-executable".to_owned(),
        "-module-name".to_owned(),
        unit.module_name.clone(),
        "-parse-as-library".to_owned(),
        "-disable-implicit-concurrency-module-import".to_owned(),
        "-disable-implicit-string-processing-modules".to_owned(),
        "-swift-version".to_owned(),
        mode,
    ];
    argv.extend(crate::clang::words(unit.settings.get("OTHER_SWIFT_FLAGS")));
    // R0 (ADR-0019): the checkout path exists only inside the two prefix
    // maps — it is erased from the tool's path handling, so the binary's
    // recorded paths are root-independent.
    // swiftc's driver takes each prefix map as its own option plus a
    // value argument (`-file-prefix-map old=new`); the joined
    // `-file-prefix-map=old=new` spelling is an unknown argument.
    argv.push("-file-prefix-map".to_owned());
    argv.push(format!("{}=@repo", root.display()));
    argv.push("-debug-prefix-map".to_owned());
    argv.push(format!("{}=@repo", root.display()));
    argv.push("-o".to_owned());
    argv.push(root.join(&out_rel).display().to_string());
    for source in &unit.sources {
        argv.push(root.join(source).display().to_string());
    }

    let mut settings = base_settings(&unit.module_name, &config.platform, &config.min_os);
    settings.insert("package".to_owned(), unit.package.clone());
    settings.insert("host".to_owned(), "toolchain".to_owned());
    let rewriter = KeyRewriter::new(root);
    let tokens = rewriter
        .rewrite_argv(&argv)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let mut builder = hbr_cas::KeyBuilder::new(Domain::Plugin)
        .toolchain_fingerprint(config.toolchain_fingerprint.clone())
        .args(tokens);
    for (token, digest) in &inputs {
        builder = builder.input(token.clone(), *digest);
    }
    for (key, value) in &settings {
        builder = builder.setting(key, value);
    }
    let key = hbr_cas::ActionKey::of(&builder.build());
    let normalized = rewriter
        .rewrite_argv(&argv)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let id =
        ActionId::new(format!("macro:{}", unit.module_name)).expect("module ids are non-empty");
    Ok(MacroAction {
        id,
        key,
        argv,
        normalized,
        env_path: config.env_path.clone(),
        root: config.root.clone(),
        out_path: PathBuf::from(&out_rel),
        driver: Arc::clone(&config.driver),
    })
}

/// One built macro plugin a dependent loads (`-load-plugin-executable
/// <executable>#<module>`, HM-44 A1): the repo-relative executable path,
/// the plugin module name, and the macro build's action key, which rides
/// the dependent's key so a macro source edit invalidates exactly the
/// dependents (the constructive trace; ADR-0019 — identity over content).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroPluginInput {
    /// The plugin module name (the `#<module>` half).
    pub module: String,
    /// The macro executable, repo-relative
    /// (`build/macros/MyMacros/MyMacros`).
    pub executable: String,
    /// The key of the macro action that produces `executable`.
    pub key: hbr_cas::ActionKey,
}

/// One toolchain-provided plugin executable discovered through the
/// toolchain model (HM-44 A4): the plugin's module name (the executable's
/// stem — a toolchain plugin executable serves one plugin module) and its
/// absolute path inside the probed toolchain. Toolchain paths sit outside
/// the worktree root, so they never enter a key preimage (§5.2); their
/// identity rides the toolchain fingerprint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolchainPlugin {
    /// The plugin module name (`SwiftTesting`, `Observation`).
    pub name: String,
    /// The executable's absolute path inside the toolchain.
    pub path: PathBuf,
}

/// Discovers the toolchain's compiler plugin search directories (HM-44
/// A4): `usr/lib/swift/host/plugins` and `usr/lib/swift/host/plugins/testing`
/// under the probed toolchain directory, kept only when present. The
/// swift compile argv emits each as `-plugin-path <absolute>` (the
/// swift-testing `TestingMacros` plugin lives in the `testing` subdir,
/// the swift-nio corpus test targets needed it); the key side drops the
/// pair, because the toolchain identity rides the toolchain fingerprint.
#[must_use]
pub fn plugin_search_paths(toolchain_dir: &Path) -> Vec<PathBuf> {
    [
        "usr/lib/swift/host/plugins",
        "usr/lib/swift/host/plugins/testing",
    ]
    .iter()
    .map(|relative| toolchain_dir.join(relative))
    .filter(|dir| dir.is_dir())
    .collect()
}

/// Discovers the toolchain-provided plugin executables (HM-44 A4:
/// "Toolchain-provided plugins are discovered via the toolchain model,
/// not hard-coded paths"). The search roots come FROM the probed
/// [`ToolchainLayout`] — its `toolchain_dir` — never from literals: the
/// probe enumerates the toolchain's `SwiftPM` host-plugin directories
/// (`usr/lib/swift/host/pm`, then `usr/lib/swift/pm`), keeping the
/// regular, non-empty files, sorted by module name. The exact
/// system-plugin layout shifts across toolchains (the HM-42 scan-schema
/// precedent): a directory the probe does not know yields an honest empty
/// set, never a hard-coded substitute; the macOS corpus job records the
/// real per-toolchain fixtures.
#[must_use]
pub fn discover_toolchain_plugins(layout: &ToolchainLayout) -> Vec<ToolchainPlugin> {
    let mut plugins = Vec::new();
    let relative_roots = ["usr/lib/swift/host/pm", "usr/lib/swift/pm"];
    for relative in relative_roots {
        let dir = layout.toolchain_dir.join(relative);
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            if !metadata.is_file() || metadata.len() == 0 {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            plugins.push(ToolchainPlugin {
                name: name.to_owned(),
                path,
            });
        }
    }
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    plugins.dedup_by(|a, b| a.name == b.name);
    plugins
}

/// The shared §6-scrubbed env for one invocation (mirrors
/// [`crate::actions`]).
fn scrubbed_env(env_path: &str, ctx: &ExecCtx) -> BTreeMap<String, String> {
    let raw = BTreeMap::from([("PATH".to_owned(), env_path.to_owned())]);
    EnvPolicy::from_env(&raw, &ctx.scratch_dir).scrub()
}

impl Action for MacroAction {
    fn kind(&self) -> ActionKind {
        ActionKind::custom("macro")
    }

    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn key(&self) -> hbr_cas::ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        let request = ToolRequest {
            argv: self.argv.clone(),
            env: scrubbed_env(&self.env_path, ctx),
            cwd: self.root.clone(),
            tag: "compile".to_owned(),
            ..ToolRequest::default()
        };
        let response = self.driver.run(&request)?;
        if response.exit != 0 {
            let stderr = String::from_utf8_lossy(&response.stderr);
            let error = CompileError::ToolFailed {
                detail: format!(
                    "swiftc exited {} with stderr: {}",
                    response.exit,
                    stderr.trim()
                ),
            };
            return Err(error.diagnostic());
        }
        let bytes = std::fs::read(self.root.join(&self.out_path)).map_err(|e| {
            CompileError::OutputInvalid {
                path: self.out_path.display().to_string(),
                detail: e.to_string(),
            }
            .diagnostic()
        })?;
        Ok(ActionOutput { payload: bytes })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trust_policy_defaults_to_deny_all() {
        let trust = MacroTrust::default();
        assert!(!trust.is_trusted("Anything"));
        let trust = MacroTrust::from_list(["MacroSample", "Other"]);
        assert!(trust.is_trusted("MacroSample"));
        assert!(!trust.is_trusted("macroSample"), "the policy is exact");
    }

    #[test]
    fn trust_from_manifest_reads_the_macros_section() {
        let manifest = hbr_model::Manifest::from_toml_str(
            "[project]\nname = \"S\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n\n[macros]\ntrusted = [\"MacroSample\"]\n",
        )
        .expect("parses");
        let trust = MacroTrust::from_manifest(&manifest);
        assert!(trust.is_trusted("MacroSample"));
        assert!(!trust.is_trusted("Other"));

        let minimal = hbr_model::Manifest::from_toml_str(
            "[project]\nname = \"S\"\nplatforms = [\"macos\"]\nmin_os = \"13.0\"\n",
        )
        .expect("parses");
        assert!(
            !MacroTrust::from_manifest(&minimal).is_trusted("MacroSample"),
            "no [macros] section denies every package"
        );
    }

    #[test]
    fn plugin_search_paths_lists_only_the_existing_host_plugin_dirs() {
        let root = std::env::temp_dir().join(format!("hbr-macros-plugins-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        assert!(
            plugin_search_paths(&root).is_empty(),
            "no plugin dirs, no flags"
        );
        std::fs::create_dir_all(root.join("usr/lib/swift/host/plugins/testing")).expect("dir");
        assert_eq!(
            plugin_search_paths(&root),
            vec![
                root.join("usr/lib/swift/host/plugins"),
                root.join("usr/lib/swift/host/plugins/testing"),
            ],
            "the root plugins dir then the testing subdirectory"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
