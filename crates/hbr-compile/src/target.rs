//! The model-consumption entry point (Architecture v2 A.5: "the graph,
//! compile, link and bundle crates consume ONLY the model"): one compile
//! action per [`Target`] source for the C-family (routed by file
//! extension), ONE module compile action per swift target (HM-25: a batch/
//! WMO invocation compiles the whole module), plus the settings-driven
//! expansion and the prefix-header PCH lowering (HM-24).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_cas::ActionKey;
use hbr_graph::Action;
use hbr_model::{Platform, Product, Target};

use crate::actions::{ClangUnit, CompileConfig, PchInput, PchUnit, module_output_dir};
use crate::actions::{
    PchAction, SwiftUnit, clang_action, pch_action, sanitizer_embed_action, swiftc_action,
};
use crate::clang::source_language;
use crate::error::{CompileError, CompileResult};
use crate::flags::SettingNotice;
use crate::swift::parses_as_library;

/// The C-family and swift settings the factories synthesize argv from
/// (HM-24 C-family set; HM-25 swift set; HM-43 the mixed-target set): the
/// closed set this crate maps onto flags. Anything else in the stack is
/// other milestones' surface and stays untouched.
const KNOWN_SETTINGS: [&str; 26] = [
    "CONFIGURATION",
    "GCC_PREPROCESSOR_DEFINITIONS",
    "HEADER_SEARCH_PATHS",
    "OTHER_CFLAGS",
    "OTHER_CPLUSPLUSFLAGS",
    "C_LANGUAGE_STANDARD",
    "CLANG_CXX_LANGUAGE_STANDARD",
    "CLANG_ENABLE_MODULES",
    "GCC_OPTIMIZATION_LEVEL",
    "GCC_GENERATE_DEBUGGING_SYMBOLS",
    "GCC_PREFIX_HEADER",
    "MACOSX_DEPLOYMENT_TARGET",
    "SWIFT_VERSION",
    "SWIFT_STRICT_CONCURRENCY",
    "SWIFT_OPTIMIZATION_LEVEL",
    "SWIFT_COMPILATION_MODE",
    "SWIFT_OBJC_INTERFACE_HEADER_NAME",
    "SWIFT_OBJC_BRIDGING_HEADER",
    "SWIFT_OBJC_INTEROP_MODE",
    "COMPILER_INDEX_STORE_ENABLE",
    "FRAMEWORK_SEARCH_PATHS",
    "OTHER_SWIFT_FLAGS",
    "SWIFT_PACKAGE_NAME",
    "PRODUCT_MODULE_NAME",
    "ENABLE_TESTING_SEARCH_PATHS",
    "SWIFTPM_RESOURCE_ACCESSOR_HEADER",
];

/// The settings the expansion resolves for the argv syntheses (HM-45): the
/// plumbing set plus every flags-catalog row (data-driven — a new table
/// row expands automatically).
pub(crate) fn compile_settings_catalog() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = KNOWN_SETTINGS.to_vec();
    for entry in crate::flags::FLAGS_TABLE {
        if !out.contains(&entry.setting) {
            out.push(entry.setting);
        }
    }
    out
}

/// The effective settings stack for one target: the caller-composed stack
/// when [`CompileConfig`] carries one, otherwise the target's own settings
/// layer (the callers without a project; conditional assignments resolve
/// with all condition parameters absent — the `stack.resolve` contract).
pub(crate) fn effective_stack(config: &CompileConfig, target: &Target) -> hbr_model::SettingsStack {
    if let Some(stack) = &config.settings_stack {
        return stack.clone();
    }
    let mut stack = hbr_model::SettingsStack::new();
    stack.push_layer(hbr_model::layer_names::TARGET, target.settings.clone());
    stack
}

/// Expands the known C-family settings through the effective stack, fail
/// closed: an expansion failure is `HBR-0610`, never a silently dropped
/// setting (§1 non-goals; the typed `hbr-model` expansion diagnostics
/// surface their detail).
pub(crate) fn expanded_settings(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<BTreeMap<String, String>> {
    let stack = effective_stack(config, target);
    let mut out = BTreeMap::new();
    for name in compile_settings_catalog() {
        match stack.resolve(name) {
            Ok(Some(value)) => {
                out.insert(name.to_owned(), value);
            }
            Ok(None) => {}
            Err(error) => {
                return Err(CompileError::SettingUnresolved {
                    setting: name.to_owned(),
                    detail: error.to_string(),
                });
            }
        }
    }
    Ok(out)
}

/// The Swift module name of one target: the c99-extended form of the
/// declared `PRODUCT_MODULE_NAME` (Xcode/SwiftPM lower it from the product
/// name) when present, else the mangled target name. The module name keys
/// `-module-name`, the `build/<module>` output layout and the dependency
/// search paths, so a hyphenated target (`iina-cli`) compiles as
/// `iina_cli` (SwiftPM/Xcode's `c99extidentifier` derivation) while its
/// product keeps the original name.
#[must_use]
pub fn target_module_name(target: &Target) -> String {
    let declared = target
        .settings
        .get("PRODUCT_MODULE_NAME")
        .map(String::as_str)
        .filter(|name| !name.is_empty() && !name.contains('$'));
    hbr_model::swift_module_name(declared.unwrap_or(&target.name))
}

/// [`target_module_name`] against the target's expanded settings (a
/// `PRODUCT_MODULE_NAME` macro reference resolves before the mangling).
pub(crate) fn resolved_module_name(target: &Target, settings: &BTreeMap<String, String>) -> String {
    let declared = settings
        .get("PRODUCT_MODULE_NAME")
        .map(String::as_str)
        .filter(|name| !name.is_empty() && !name.contains('$'));
    hbr_model::swift_module_name(declared.unwrap_or(&target.name))
}

/// The not-supported notices for one target's settings (HM-45 A2): the
/// union of the stack layers' defined keys, classified by the flags
/// catalog — a key counts when its top-most defining layer carries a
/// non-empty value (raw, unexpanded: the notice names the setting, it
/// never evaluates it). Conditional keys (`KEY[sdk=…]`) classify under
/// their stripped name.
pub(crate) fn target_setting_notices(
    config: &CompileConfig,
    target: &Target,
) -> Vec<SettingNotice> {
    let stack = effective_stack(config, target);
    let mut defined: BTreeMap<&str, &str> = BTreeMap::new();
    for layer in stack.layers() {
        for (key, value) in layer.values() {
            let name = key.split('[').next().unwrap_or(key);
            defined.insert(name, value.as_str());
        }
    }
    defined
        .into_iter()
        .filter(|(_, value)| !value.is_empty())
        .filter_map(|(name, _)| classify_setting_name(name))
        .collect()
}

/// The catalog classification of one raw setting name (the conditional
/// suffix already stripped).
fn classify_setting_name(name: &str) -> Option<SettingNotice> {
    crate::flags::classify_setting(name)
}

/// Lowers the target's prefix header into one PCH action (HM-24 A4): the
/// honest subset is C headers — anything else is a typed rejection, never
/// a silent skip. `None` when the target declares no prefix header.
///
/// # Errors
///
/// [`CompileError::SourceUnsupported`] (`HBR-0609`) for a non-`.h` prefix
/// header; [`CompileError::SourceUnreadable`] / [`CompileError::KeyInvalid`]
/// as for [`pch_action`].
fn lower_prefix_header(
    config: &CompileConfig,
    target: &Target,
    settings: &BTreeMap<String, String>,
    platform: &str,
    min_os: &str,
) -> CompileResult<Option<PchAction>> {
    let Some(prefix_header) = settings.get("GCC_PREFIX_HEADER") else {
        return Ok(None);
    };
    if Path::new(prefix_header)
        .extension()
        .and_then(|extension| extension.to_str())
        != Some("h")
    {
        return Err(CompileError::SourceUnsupported {
            path: prefix_header.clone(),
        });
    }
    let stem = Path::new(prefix_header)
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or(prefix_header);
    let module = resolved_module_name(target, settings);
    let pch_unit = PchUnit {
        module_name: module.clone(),
        prefix_header: prefix_header.clone(),
        headers: Vec::new(),
        out_pch: format!("build/{module}/{stem}.pch"),
        dep_file: format!("build/{module}/{stem}.pch.d"),
        platform: platform.to_owned(),
        min_os: min_os.to_owned(),
        settings: settings.clone(),
        overlay: None,
    };
    Ok(Some(pch_action(config, &pch_unit)?))
}

/// Builds the per-source compile actions for a canonical [`Target`] along
/// with the declared object artifacts (HM-25): `.swift` files lower into
/// ONE [`swiftc_action`] module action carrying every swift source, `.c`/
/// `.cc`/`.cpp`/`.m`/`.mm` into [`clang_action`] units, and every other
/// file type fails closed with `HBR-0609` (§1 non-goals: "delegate or
/// reject with a typed diagnostic; never silently skip"). Actions come
/// back sorted by id; the objects carry the repo-relative paths and the
/// owning action keys the link stage consumes (PCH artifacts are not link
/// inputs and declare none).
///
/// The target's expanded settings (HM-24/HM-25: the known C-family and
/// swift sets resolved through the effective stack) drive both argv
/// syntheses. A target whose settings declare `GCC_PREFIX_HEADER` lowers
/// one extra [`pch_action`] per target; every clang unit of the target
/// loads the `.pch` and embeds the PCH action key, so the prefix header
/// and its includes invalidate exactly the dependents (HM-24 A4).
///
/// Sources have no header inputs yet — on the first build only the source
/// digests are known; callers re-plan with `.d`-normalized header inputs
/// ([`normalize_depfile`](crate::normalize_depfile)) to pick up header
/// invalidation. Output paths follow the deterministic `build/<target>/…`
/// layout.
///
/// # Errors
///
/// [`CompileError::SourceUnsupported`] (`HBR-0609`) for unknown file types;
/// [`CompileError::SettingUnresolved`] (`HBR-0610`) when a setting fails to
/// expand; [`CompileError::SwiftSettingInvalid`] (`HBR-0612`) when a swift
/// setting carries an unknown value;
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for the underlying
/// factories.
pub fn target_compile_plan(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<TargetCompilePlan> {
    target_compile_plan_with_plugins(config, target, &[])
}

/// [`target_compile_plan`] with the built macro plugins the Swift module
/// loads (`-load-plugin-executable`, HM-44 A1 / HM-55): the CLI passes
/// the `.macro` targets' built executables so consumers of a `SwiftPM`
/// macro package find the implementation.
///
/// # Errors
///
/// As [`target_compile_plan`].
pub fn target_compile_plan_with_plugins(
    config: &CompileConfig,
    target: &Target,
    macro_plugins: &[crate::macros::MacroPluginInput],
) -> CompileResult<TargetCompilePlan> {
    let mut settings = expanded_settings(config, target)?;
    // `ENABLE_TESTING_SEARCH_PATHS` is SwiftPM's project-wide switch (a
    // plain test-support target imports XCTest through it); the model's
    // `Product::TestBundle` keeps the Xcode test-bundle default.
    let testing_search_paths = settings
        .get("ENABLE_TESTING_SEARCH_PATHS")
        .is_some_and(|value| value == "YES");
    if target.product == Product::TestBundle || testing_search_paths {
        apply_xctest_search_paths(&mut settings, config);
    }
    let notices = target_setting_notices(config, target);
    // HM-45 A2/A3: the notices ride the plan; the LTO decision refuses
    // at plan time when the backend lacks support.
    if let crate::flags::LtoDecision::Refuse { backend, detail } =
        crate::flags::lto_decision(&settings, config.link_backend)?
    {
        return Err(CompileError::LtoBackendUnsupported {
            backend: backend.as_str().to_owned(),
            detail,
        });
    }
    let min_os = settings
        .get("MACOSX_DEPLOYMENT_TARGET")
        .cloned()
        .unwrap_or_else(|| target.min_os.clone());
    let platform = target
        .primary_platform()
        .ok_or(CompileError::KeyInvalid {
            detail: format!("target {} declares no platform to compile for", target.name),
        })?
        .as_str()
        .to_owned();

    // The prefix header lowers one PCH action per target (HM-24 A4); the
    // PCH's key is embedded into every clang unit's key.
    let pch = lower_prefix_header(config, target, &settings, &platform, &min_os)?;

    // The importers lower `@repo/`-anchored renderings (HM-35's
    // ResolvedPath display rides the sources verbatim); the compile
    // units consume the repo-relative path the token namespace stores
    // (HM-113 A2: the Pods-integrated import compiles). Anchors other
    // than `@repo` are not repo files and refuse below.
    let sources: Vec<String> = target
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
    let swift_sources: Vec<String> = sources
        .iter()
        .filter(|s| swift_extension(s))
        .cloned()
        .collect();
    // The Swift module name (SwiftPM/Xcode `c99extidentifier` derivation):
    // a hyphenated target compiles as `iina_cli`; the target/product name
    // itself stays unchanged.
    let module = resolved_module_name(target, &settings);
    // The module output dir (HM-71 A2): the planner prefixes the
    // platform dir so no two platforms' outputs collide.
    let module_dir = module_output_dir(config, &module);
    let mut actions: Vec<Arc<dyn Action>> = Vec::with_capacity(target.sources.len());
    let mut objects: Vec<ObjectArtifact> = Vec::new();
    let mut swift_lowered = false;
    for source in &sources {
        if clang_source(source) {
            let stem = source_stem(source);
            let unit = ClangUnit {
                module_name: module.clone(),
                source: source.clone(),
                headers: Vec::new(),
                settings: settings.clone(),
                pch: pch.as_ref().map(|action| PchInput {
                    path: action_out_path(action),
                    key: action.key(),
                }),
                out_object: format!("{module_dir}/{stem}.o"),
                dep_file: format!("{module_dir}/{stem}.d"),
                platform: platform.clone(),
                min_os: min_os.clone(),
                // HM-42 slice 3: target-level TU module wiring rides the
                // callers that hold the workspace scan graph (HM-43's
                // mixed factory wires the mixed targets).
                modules: Vec::new(),
                swift_header: None,
                overlay: None,
            };
            let action = clang_action(config, &unit)?;
            objects.push(ObjectArtifact {
                path: unit.out_object.clone(),
                key: action.key(),
                module_bundle: false,
            });
            actions.push(Arc::new(action));
        } else if swift_extension(source) && !swift_lowered {
            // HM-25: one module action per target, every swift source on
            // it — a batch/WMO compile is one invocation per module, so a
            // one-source edit re-runs exactly the owning module's action
            // (A1). Later clang sources must still lower, so this rides a
            // flag, not a loop break.
            swift_lowered = true;
            let unit = SwiftUnit {
                module_name: module.clone(),
                sources: swift_sources.clone(),
                module_map: None,
                imported_modules: Vec::new(),
                min_os: min_os.clone(),
                platform: platform.clone(),
                settings: settings.clone(),
                parse_as_library: parses_as_library(target.product, &swift_sources),
                num_threads: None,
                // HM-42 slice 3: target-level TU module wiring rides the
                // callers that hold the workspace scan graph (HM-43's
                // mixed factory wires the mixed targets).
                module_inputs: Vec::new(),
                bridging_header: None,
                overlay: None,
                // HM-44: the macro-plugin edge rides the caller's macro
                // table (HM-55 passes the built `.macro` executables).
                macro_plugins: macro_plugins.to_vec(),
                // HM-25 A1: the target's direct swift-module deps lead the
                // `-I` search path (the transitive closure rides the
                // config the caller composes from the loaded graph).
                swift_module_deps: target
                    .deps
                    .iter()
                    .filter(|dependency| dependency.kind == hbr_model::DependencyKind::Target)
                    .map(|dependency| hbr_model::swift_module_name(&dependency.name))
                    .collect(),
            };
            let action = swiftc_action(config, &unit)?;
            objects.extend(action.objects().iter().map(|path| ObjectArtifact {
                path: path.clone(),
                key: action.key(),
                module_bundle: true,
            }));
            actions.push(Arc::new(action));
        } else if !clang_source(source) && !swift_extension(source) {
            return Err(CompileError::SourceUnsupported {
                path: source.clone(),
            });
        }
    }
    if let Some(pch_action) = pch {
        actions.push(Arc::new(pch_action));
    }
    plan_sanitizer_embeds(config, target, &settings, &mut actions)?;
    actions.sort_by_key(|action| action.id());
    Ok(TargetCompilePlan {
        actions,
        objects,
        notices,
    })
}

/// The declared object artifact of one compile action (HM-25): the
/// repo-relative path and the CAS key its bytes live under (the link
/// stage's input evidence).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectArtifact {
    /// The object path, repo-relative (`build/<target>/<stem>.o`).
    pub path: String,
    /// The key of the compile action that produces the object (for a swift
    /// target, the module action's key — the object bytes ride its
    /// [`crate::ModuleProduct`] payload).
    pub key: ActionKey,
    /// `true` when the CAS payload under `key` is the canonical
    /// [`ModuleProduct`](crate::ModuleProduct) bundle of a swift module action (per-object bytes
    /// extract for cache-hit digests); `false` when the payload is the
    /// object's own bytes (clang).
    pub module_bundle: bool,
}

/// Plans one runtime-library embed action per requested sanitizer (HM-45
/// A4): the runtime resolves through the probed toolchain's clang
/// resource dir, failing closed (`HBR-0623`) when the toolchain or the
/// runtime is absent.
fn plan_sanitizer_embeds(
    config: &CompileConfig,
    target: &Target,
    settings: &BTreeMap<String, String>,
    actions: &mut Vec<Arc<dyn Action>>,
) -> CompileResult<()> {
    for sanitizer in crate::flags::sanitizers_requested(settings)? {
        let toolchain = config.toolchain_dir.as_ref().ok_or_else(|| {
            CompileError::SanitizerRuntimeUnresolved {
                detail: "no toolchain was probed; the sanitizer runtime cannot resolve".to_owned(),
            }
        })?;
        let runtime = crate::flags::sanitizer_runtime_path(toolchain, sanitizer)?;
        actions.push(Arc::new(sanitizer_embed_action(
            &config.root,
            &target.name,
            sanitizer,
            &runtime,
        )?));
    }
    Ok(())
}

/// The typed result of the target lowering (HM-25): the graph actions plus
/// the declared object artifacts the link stage consumes, and the HM-45
/// not-supported setting notices the plan surfaces (A2).
#[derive(Clone)]
pub struct TargetCompilePlan {
    /// The compile actions, sorted by id.
    pub actions: Vec<Arc<dyn Action>>,
    /// The declared object artifacts, in action order (the link inputs).
    pub objects: Vec<ObjectArtifact>,
    /// The not-supported setting notices (HM-45 A2): known
    /// compile-affecting settings with no flags-table mapping, named —
    /// never silently dropped.
    pub notices: Vec<SettingNotice>,
}

/// Builds the per-source compile actions for a canonical [`Target`] (the
/// HM-25 plan's action half).
///
/// # Errors
///
/// As [`target_compile_plan`].
pub fn target_compile_actions(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<Vec<Arc<dyn Action>>> {
    Ok(target_compile_plan(config, target)?.actions)
}

/// The PCH action's output path, for the units' [`PchInput`] wiring.
fn action_out_path(action: &PchAction) -> String {
    // The PCH argv carries the repo-relative output right after `-o`.
    let argv = action.argv();
    argv.iter()
        .position(|element| element == "-o")
        .and_then(|index| argv.get(index + 1))
        .cloned()
        .unwrap_or_default()
}

/// One platform's slice of a multi-platform target's compile plan (HM-71
/// A2): the canonical platform, the distinct build dir its outputs live
/// under (`build/<platform>`), and the per-platform plan (the module
/// outputs under `build/<platform>/<target>`, the destination-derived
/// triple).
#[derive(Clone)]
pub struct PlatformCompilePlan {
    /// The canonical platform this plan compiles for (one entry per
    /// supported platform, in `Target::multi_platform_set` order).
    pub platform: Platform,
    /// The repo-relative build dir this platform's outputs live under —
    /// distinct across the plan set, so no two platforms collide.
    pub build_dir: String,
    /// The per-platform compile plan.
    pub plan: TargetCompilePlan,
}

impl std::fmt::Debug for PlatformCompilePlan {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("PlatformCompilePlan")
            .field("platform", &self.platform)
            .field("build_dir", &self.build_dir)
            .field("objects", &self.plan.objects)
            .finish_non_exhaustive()
    }
}

/// Plans one compile plan per supported platform (HM-71 A2): the
/// planner consults [`Target::multi_platform_set`] (the declared
/// platforms, duplicates collapsed, the `SUPPORTS_MACCATALYST`
/// expansion) and lowers the target once per platform — each slice
/// carries its own destination (`Destination::for_platform`), its own
/// platform settings context (`KEY[platform=…]` conditionals resolve
/// against the slice's platform) and its own `build/<platform>/` build
/// dir, so the per-platform outputs never collide.
///
/// # Errors
///
/// [`CompileError::MultiPlatformPlanInvalid`] (`HBR-3102`) when the
/// target declares no platform to plan for or the derived build dirs
/// collide (a defensive guard — the canonical names are distinct);
/// [`CompileError::SourceUnsupported`], [`CompileError::SettingUnresolved`]
/// and the other target-plan errors as in [`target_compile_plan`].
pub fn multi_platform_compile_plans(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<Vec<PlatformCompilePlan>> {
    let set = target.multi_platform_set();
    if set.is_empty() {
        return Err(CompileError::MultiPlatformPlanInvalid {
            detail: format!("target {} declares no platform to compile for", target.name),
        });
    }
    let mut plans = Vec::with_capacity(set.len());
    for platform in &set {
        let slice = Target {
            platforms: vec![*platform],
            ..target.clone()
        };
        let per_platform = config
            .clone()
            .destination(Some(hbr_model::Destination::for_platform(*platform)))
            .platform(platform.as_str())
            .build_dir_prefix(Some(platform.as_str().to_owned()));
        let plan = target_compile_plan(&per_platform, &slice)?;
        let build_dir = format!("build/{}", platform.as_str());
        if plans
            .iter()
            .any(|p: &PlatformCompilePlan| p.build_dir == build_dir)
        {
            return Err(CompileError::MultiPlatformPlanInvalid {
                detail: format!(
                    "platforms {:?} and {} derive the same build dir {build_dir}",
                    plans
                        .iter()
                        .map(|p| p.platform.as_str())
                        .collect::<Vec<_>>(),
                    platform.as_str(),
                ),
            });
        }
        plans.push(PlatformCompilePlan {
            platform: *platform,
            build_dir,
            plan,
        });
    }
    Ok(plans)
}

/// `true` when the source routes to clang (the HM-24 language set).
pub(crate) fn clang_source(source: &str) -> bool {
    source_language(source).is_some()
}

/// The extension-stripped source path, for the deterministic output names.
pub(crate) fn source_stem(source: &str) -> String {
    let extension = Path::new(source)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or_default();
    source.strip_suffix(extension).map_or_else(
        || source.to_owned(),
        |stem| stem.trim_end_matches('.').to_owned(),
    )
}

/// `true` when the source carries the `.swift` extension.
pub(crate) fn swift_extension(source: &str) -> bool {
    Path::new(source)
        .extension()
        .is_some_and(|extension| extension == "swift")
}

/// Adds the `XCTest` search paths to a target's settings: the Swift module
/// lives in the platform's `Developer/usr/lib` (`-I`) and the framework in
/// `Developer/Library/Frameworks` (`-F`), the same pair Xcode composes for
/// a test target and `SwiftPM` gives every target of a package. Without
/// them a `SwiftPM` test target fails `no such module 'XCTest'` and a
/// test-support target fails on `#import <XCTest/XCTest.h>`.
fn apply_xctest_search_paths(settings: &mut BTreeMap<String, String>, config: &CompileConfig) {
    let Some(sdk_root) = config.sdk_root.as_deref() else {
        return;
    };
    let Some(developer) = sdk_root.parent().and_then(Path::parent) else {
        return;
    };
    let module_dir = developer.join("usr").join("lib").display().to_string();
    let framework_dir = developer
        .join("Library")
        .join("Frameworks")
        .display()
        .to_string();
    for (key, dir) in [
        ("HEADER_SEARCH_PATHS", module_dir),
        ("FRAMEWORK_SEARCH_PATHS", framework_dir),
    ] {
        let entry = settings.entry(key.to_owned()).or_default();
        if !entry.split_whitespace().any(|existing| existing == dir) {
            if !entry.is_empty() {
                entry.push(' ');
            }
            entry.push_str(&dir);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_bundle_adds_the_xctest_search_paths() {
        let mut settings = BTreeMap::new();
        let config = CompileConfig {
            jobs: 0,
            swift_module_closure: Vec::new(),
            root: std::path::PathBuf::from("/repo"),
            driver: Arc::new(hbr_fixtures::FakeDriver::new(Vec::new())),
            toolchain_fingerprint: "fp".to_owned(),
            sdk_fingerprint: None,
            sdk_root: Some(std::path::PathBuf::from(
                "/Xcode/Platforms/MacOSX.platform/Developer/SDKs/MacOSX.sdk",
            )),
            settings_stack: None,
            toolchain_plugins: Vec::new(),
            sdk: None,
            link_backend: crate::flags::LinkBackend::Ld64,
            toolchain_dir: None,
            swift_incremental: crate::incremental::SwiftIncremental::Off,
            env_path: "/usr/bin:/bin".to_owned(),
            platform: "macos".to_owned(),
            min_os: "13.0".to_owned(),
            destination: None,
            arch: None,
            build_dir_prefix: None,
        };
        apply_xctest_search_paths(&mut settings, &config);
        assert_eq!(
            settings.get("HEADER_SEARCH_PATHS").map(String::as_str),
            Some("/Xcode/Platforms/MacOSX.platform/Developer/usr/lib")
        );
        assert_eq!(
            settings.get("FRAMEWORK_SEARCH_PATHS").map(String::as_str),
            Some("/Xcode/Platforms/MacOSX.platform/Developer/Library/Frameworks")
        );
        // Idempotent: a second pass never duplicates the entries.
        apply_xctest_search_paths(&mut settings, &config);
        assert_eq!(
            settings["HEADER_SEARCH_PATHS"],
            "/Xcode/Platforms/MacOSX.platform/Developer/usr/lib"
        );
    }

    #[test]
    fn source_routing_covers_the_phase_1_extension_set() {
        assert!(clang_source("src/a.c"));
        assert!(clang_source("src/a.mm"));
        assert!(!clang_source("src/a.swift"));
        assert!(!clang_source("src/a.storyboard"));
        assert_eq!(source_stem("src/a.c"), "src/a");
    }
}
