//! The `@sdk` seam for SDK-external modules (HM-42 slice 2): modules the
//! scanner reports outside the worktree root — a `swiftPrebuiltExternal`
//! interface or a clang module map recorded inside the SDK — resolve
//! through the probed SDK ([`hbr_toolchain::Sdk`], the HM-17 probe), never
//! through a synthesized path.
//!
//! The contract mirrors the §5.2 `-isysroot` rule: the SDK root cannot
//! enter a key preimage ([`KeyRewriter`](hbr_cas::KeyRewriter) rejects
//! out-of-root absolute paths), so an SDK-resolved interface rides the
//! importers' argv as an absolute path inside the SDK root while the KEY
//! side drops the token — SDK identity is carried by the key's
//! `sdk_fingerprint`, exactly like `-sdk`/`-isysroot`. A recorded
//! out-of-root path inside NEITHER the worktree root NOR the probed SDK
//! root has no identity cover and fails closed as `HBR-0618`. Without a
//! probed SDK the out-of-root modules stay toolchain-resolved (the
//! slice-1 behavior): no flag, no refusal, keys unchanged.

use std::collections::BTreeMap;
use std::path::Path;

use crate::CompileConfig;
use crate::error::{CompileError, CompileResult};
use crate::scan::{ModuleScanGraph, ModuleScanNode, ScanModuleKind};

/// One SDK-external module resolution: the module's name and kind, and —
/// for a `swiftPrebuiltExternal` — the interface path INSIDE the SDK root
/// the importers load through `-fmodule-file=`. A clang external is
/// sysroot-resolved (`interface` is `None`; its identity rides the SDK
/// fingerprint).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SdkExternal {
    /// The module name (`"ExtKit"`).
    pub module: String,
    /// The scan kind (`swiftPrebuiltExternal` or `clang`).
    pub kind: ScanModuleKind,
    /// The interface path inside the SDK root (swift prebuilt externals
    /// only); `None` for sysroot-resolved clang externals and for
    /// externals the scanner recorded without a usable path.
    pub interface: Option<String>,
}

/// The resolved SDK-external modules of one scan graph (or one merged
/// module table), keyed by module name.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SdkResolved {
    externals: BTreeMap<String, SdkExternal>,
}

impl SdkResolved {
    /// The resolution of `name`, when it is SDK-external.
    #[must_use]
    pub fn resolved(&self, name: &str) -> Option<&SdkExternal> {
        self.externals.get(name)
    }

    /// The resolved external module names, sorted.
    #[must_use]
    pub fn names(&self) -> Vec<&str> {
        self.externals.keys().map(String::as_str).collect()
    }

    /// The number of resolved externals.
    #[must_use]
    pub fn len(&self) -> usize {
        self.externals.len()
    }

    /// `true` when nothing resolved as SDK-external.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.externals.is_empty()
    }
}

/// `true` when `path` is an absolute path that the worktree-root
/// [`PathToken`](hbr_fs::PathToken) accepts (repo-internal).
fn repo_internal(path: &str) -> bool {
    hbr_fs::PathToken::new(path).is_ok()
}

/// Fails closed (`HBR-0618`) for an out-of-root absolute path that the
/// probed SDK root does not cover; returns the path unchanged otherwise.
fn covered_by_sdk(sdk_root: &Path, module: &str, path: &str) -> CompileResult<()> {
    if Path::new(path).starts_with(sdk_root) {
        return Ok(());
    }
    Err(CompileError::SdkExternalUnresolved {
        detail: format!(
            "{module}: the recorded path {path} is inside neither the worktree root nor the \
             probed SDK root {}",
            sdk_root.display()
        ),
    })
}

/// Resolves the SDK-external modules of `graph` through the config's
/// probed SDK (HM-42 slice 2, the `@sdk` seam). A module is SDK-external
/// when its recorded paths are outside the worktree root: a
/// `swiftPrebuiltExternal` without a repo-internal interface resolves to
/// its recorded path inside the SDK root, and a clang module without a
/// repo-internal module map resolves sysroot-covered. The probe is real:
/// with a probed SDK the settings must parse (the HM-17 `Sdk::settings`
/// read), and every recorded path must sit inside the SDK root — a path
/// with no identity cover refuses the whole run (`HBR-0618`). Without a
/// probed SDK the externals stay toolchain-resolved and unresolved.
///
/// # Errors
///
/// [`CompileError::SdkExternalUnresolved`] (`HBR-0618`) when the probed
/// SDK settings are unusable or a recorded path is covered by neither the
/// worktree root nor the probed SDK root.
pub fn resolve_sdk_externals(
    config: &CompileConfig,
    graph: &ModuleScanGraph,
) -> CompileResult<SdkResolved> {
    let sdk = config.sdk.as_deref();
    let sdk_root = sdk.map(|sdk| sdk.root.clone());
    // The probe is real: the settings read must succeed before any
    // resolution is offered (fail closed on an unusable SDK).
    if let Some(sdk) = sdk {
        let _settings = sdk
            .settings()
            .map_err(|e| CompileError::SdkExternalUnresolved {
                detail: format!("the probed SDK settings are unusable: {e}"),
            })?;
    }
    let mut externals = BTreeMap::new();
    for node in graph.nodes().values() {
        match node.kind {
            ScanModuleKind::SwiftPrebuiltExternal => {
                if external_candidate(sdk_root.as_deref(), node, true)? {
                    externals.insert(
                        node.name.clone(),
                        SdkExternal {
                            module: node.name.clone(),
                            kind: node.kind,
                            interface: sdk_root.as_deref().and_then(|_| {
                                node.module_path
                                    .clone()
                                    .filter(|p| !p.is_empty() && Path::new(p).is_absolute())
                            }),
                        },
                    );
                }
            }
            ScanModuleKind::Clang => {
                if external_candidate(sdk_root.as_deref(), node, false)? {
                    externals.insert(
                        node.name.clone(),
                        SdkExternal {
                            module: node.name.clone(),
                            kind: node.kind,
                            interface: None,
                        },
                    );
                }
            }
            // Built kinds and the accepted placeholder/source kinds have
            // their own paths; the seam never touches them.
            ScanModuleKind::Swift
            | ScanModuleKind::SwiftPlaceholder
            | ScanModuleKind::SwiftSource => {}
        }
    }
    Ok(SdkResolved { externals })
}

/// Classifies one node against the seam's policy: `Ok(true)` when the node
/// is SDK-external (recorded paths outside the worktree root), `Ok(false)`
/// when it is repo-internal (the module table owns it). With a probed SDK
/// (`sdk_root`) the recorded paths must sit inside the SDK root; `swift`
/// prebuilt externals carry their interface through (`carry_interface`),
/// clang externals resolve sysroot-covered.
fn external_candidate(
    sdk_root: Option<&Path>,
    node: &ModuleScanNode,
    carry_interface: bool,
) -> CompileResult<bool> {
    let recorded = if carry_interface {
        node.module_path.as_deref()
    } else {
        node.module_map_path.as_deref()
    };
    let Some(recorded) = recorded.filter(|p| !p.is_empty()) else {
        // Nothing recorded: the module is external to the graph and
        // toolchain-resolved without a concrete path.
        return Ok(!repo_internal_paths(node));
    };
    if repo_internal(recorded) {
        return Ok(false);
    }
    if let Some(sdk_root) = sdk_root {
        covered_by_sdk(sdk_root, &node.name, recorded)?;
    }
    // No probed SDK: the out-of-root module stays toolchain-resolved
    // (slice-1 behavior), honestly unresolved.
    Ok(true)
}

/// `true` when NONE of the node's own paths is repo-internal (a module
/// whose source files live inside the root is the graph's own, even when
/// its recorded product path is not).
fn repo_internal_paths(node: &ModuleScanNode) -> bool {
    node.source_files.iter().any(|s| repo_internal(s))
        || node.module_map_path.as_deref().is_some_and(repo_internal)
        || node.module_path.as_deref().is_some_and(repo_internal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    use hbr_fixtures::FakeDriver;

    /// The shared config shape: fixtures under `common` keep fingerprints
    /// stable; here the SDK arm is the variable under test.
    fn config(root: &Path, sdk: Option<Arc<hbr_toolchain::Sdk>>) -> CompileConfig {
        CompileConfig {
            swift_module_closure: Vec::new(),
            root: root.to_path_buf(),
            driver: Arc::new(FakeDriver::new(Vec::new())),
            toolchain_fingerprint: "compile-test-toolchain".to_owned(),
            sdk_fingerprint: Some("compile-test-sdk".to_owned()),
            sdk_root: None,
            settings_stack: None,
            toolchain_plugins: Vec::new(),
            sdk,
            link_backend: crate::flags::LinkBackend::Ld64,
            toolchain_dir: None,
            swift_incremental: crate::incremental::SwiftIncremental::Off,
            env_path: "/usr/bin:/bin".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            destination: None,
            arch: None,
            build_dir_prefix: None,
            swift_module_closure: Vec::new(),
        }
    }

    #[test]
    fn an_empty_graph_resolves_nothing() {
        let root = Path::new("/tmp/hbr-compile-sdk-empty");
        let config = config(root, None);
        let graph = ModuleScanGraph::default();
        let resolved = resolve_sdk_externals(&config, &graph).expect("resolves");
        assert!(resolved.is_empty());
    }
}
