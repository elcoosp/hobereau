//! Swift macros and compiler plugins (HM-44): the host-platform macro
//! executable action, the fail-closed `[macros]` trust policy, the
//! dependent edge (`-load-plugin-executable`), and the toolchain-provided
//! plugin discovery (A.13/D11: macros are deny-by-default).
//!
//! A macro target builds a **host** executable: the synthesized argv
//! carries `-emit-executable`, `-parse-as-library` and swiftc's two macro
//! import prohibitions (`-Xfrontend -disable-implicit-concurrency-module-import`,
//! `-Xfrontend -disable-implicit-string-processing-module-import`), never
//! a deployment triple (the host identity rides the toolchain fingerprint
//! — §5.2: the executable runs on the machine the toolchain runs on); the
//! probed SDK reaches `-sdk` when the caller carries one, and the key
//! drops the pair. The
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

/// One compiled dependency target of a macro executable (HM-55): the
/// module search directory (`-I<dir>`), the object files the host link
/// consumes, and the producing actions' keys and ids (the constructive
/// trace and the graph ordering edge).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MacroDependency {
    /// The dependency module name.
    pub module: String,
    /// The repo-relative module search directory
    /// (`build/<module>`); empty for a dependency without a Swift
    /// module.
    pub search_dir: String,
    /// The repo-relative object files the macro executable links.
    pub objects: Vec<String>,
    /// The keys of the dependency's compile actions.
    pub keys: Vec<hbr_cas::ActionKey>,
    /// The ids of the dependency's compile actions.
    pub action_ids: Vec<ActionId>,
}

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
    /// The compiled dependency targets the macro executable searches and
    /// links; empty for a macro with no dependencies.
    pub dependencies: Vec<MacroDependency>,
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
    deps: Vec<ActionId>,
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

/// One argv without the `-sdk <root>` pair: SDK identity rides the
/// fingerprint, never the key preimage (the absolute root path).
fn without_sdk(argv: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(argv.len());
    let mut skip = false;
    for token in argv {
        if skip {
            skip = false;
            continue;
        }
        if token == "-sdk" {
            skip = true;
            continue;
        }
        out.push(token.clone());
    }
    out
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
/// -parse-as-library -Xfrontend -disable-implicit-concurrency-module-import
/// -Xfrontend -disable-implicit-string-processing-module-import
/// -swift-version <mode>`
/// plus the settings' `OTHER_SWIFT_FLAGS` verbatim, both prefix maps, the
/// deterministic output `build/macros/<name>/<name>` and the sources —
/// no `-target`, no module-cache redirect (a host tool); the probed SDK
/// root rides `-sdk` when the caller carries one (the key drops the
/// pair — SDK identity rides the fingerprint). The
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
        "-Xfrontend".to_owned(),
        "-disable-implicit-concurrency-module-import".to_owned(),
        "-Xfrontend".to_owned(),
        "-disable-implicit-string-processing-module-import".to_owned(),
        "-swift-version".to_owned(),
        mode,
    ];
    for path in crate::clang::words(unit.settings.get("FRAMEWORK_SEARCH_PATHS")) {
        argv.push(format!("-F{path}"));
    }
    for path in crate::clang::words(unit.settings.get("HEADER_SEARCH_PATHS")) {
        argv.push(format!("-I{path}"));
    }
    argv.extend(crate::clang::words(unit.settings.get("OTHER_SWIFT_FLAGS")));
    // The macro target's own compiled dependencies: their Swift module
    // search dirs and object files reach this host link (the SwiftPM
    // plugin target depends on swift-syntax's products, so the executable
    // links those modules).
    for dependency in &unit.dependencies {
        if !dependency.search_dir.is_empty() {
            argv.push(format!("-I{}", dependency.search_dir));
        }
    }
    // The probed SDK reaches the host compile: without `-sdk` swiftc
    // cannot resolve the host standard library under the scrubbed env
    // (SwiftPM passes the SDK to macro builds too). The key side drops
    // the pair — SDK identity rides the fingerprint.
    if let Some(sdk_root) = &config.sdk_root {
        argv.push("-sdk".to_owned());
        argv.push(sdk_root.display().to_string());
    }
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
    for dependency in &unit.dependencies {
        for object in &dependency.objects {
            argv.push(root.join(object).display().to_string());
        }
    }
    for source in &unit.sources {
        argv.push(root.join(source).display().to_string());
    }

    let mut settings = base_settings(&unit.module_name, &config.platform, &config.min_os);
    settings.insert("package".to_owned(), unit.package.clone());
    settings.insert("host".to_owned(), "toolchain".to_owned());
    let mut deps = Vec::new();
    for dependency in &unit.dependencies {
        for (index, key) in dependency.keys.iter().enumerate() {
            settings.insert(
                format!("dep:{}:{index}", dependency.module),
                key.to_string(),
            );
        }
        deps.extend(dependency.action_ids.iter().cloned());
    }
    let key_argv = without_sdk(&argv);
    let rewriter = KeyRewriter::new(root);
    let tokens = rewriter
        .rewrite_argv(&key_argv)
        .map_err(|e| CompileError::KeyInvalid {
            detail: e.to_string(),
        })?;
    let mut builder = hbr_cas::KeyBuilder::new(Domain::Plugin)
        .toolchain_fingerprint(config.toolchain_fingerprint.clone())
        .sdk_fingerprint(config.sdk_fingerprint.clone().unwrap_or_default())
        .args(tokens);
    for (token, digest) in &inputs {
        builder = builder.input(token.clone(), *digest);
    }
    for (key, value) in &settings {
        builder = builder.setting(key, value);
    }
    let key = hbr_cas::ActionKey::of(&builder.build());
    let normalized = rewriter
        .rewrite_argv(&key_argv)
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
        deps,
    })
}

/// Builds one macro target's host executable action from the canonical
/// model target (HM-55): the expanded target settings and the dependency
/// closure's compiled products are gathered here, so the `SwiftPM` lane
/// plans a `.macro` target through the same settings stack as every
/// other target.
///
/// # Errors
///
/// [`CompileError::MacroPackageUntrusted`] (`HBR-3101`) when `package`
/// is outside [`MacroTrust`]; the settings-expansion and key errors of
/// [`macro_executable_action`].
pub fn macro_target_action(
    config: &CompileConfig,
    target: &hbr_model::Target,
    package: &str,
    dependencies: Vec<MacroDependency>,
    trust: &MacroTrust,
) -> CompileResult<MacroAction> {
    let settings = crate::target::expanded_settings(config, target)?;
    let sources = target
        .sources
        .iter()
        .map(|source| {
            source.strip_prefix("@repo/").map_or_else(
                || {
                    if source.starts_with('@') {
                        Err(CompileError::DepPathOutside {
                            path: source.clone(),
                        })
                    } else {
                        Ok(source.clone())
                    }
                },
                |rel| Ok(rel.to_owned()),
            )
        })
        .collect::<CompileResult<Vec<String>>>()?;
    macro_executable_action(
        config,
        &MacroUnit {
            package: package.to_owned(),
            module_name: target.name.clone(),
            sources,
            settings,
            dependencies,
        },
        trust,
    )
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
        &self.deps
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        // The host link writes the executable itself without creating its
        // directory (`build/macros/<name>`): create it before the tool runs.
        let output = self.root.join(&self.out_path);
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                CompileError::OutputInvalid {
                    path: parent.display().to_string(),
                    detail: e.to_string(),
                }
                .diagnostic()
            })?;
        }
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
