//! The mixed `ObjC`/Swift target lowering (HM-43): correct phase ordering and
//! header resolution for mixed-language targets and framework-style
//! headers. The plan row's three Scope nouns live here:
//!
//! 1. **Bridging header + the generated `-Swift.h` as an action output
//!    with ordering** — the swift module loads the bridging header
//!    (`-import-objc-header`, its digest as a key input) and emits the
//!    `ObjC` interface header (`-emit-objc-header`); the header is a
//!    declared [`SwiftcAction`](crate::SwiftcAction) output, and every
//!    `ObjC` TU whose source text includes it carries the swift action as a
//!    graph dep plus its key ([`SwiftHeaderInput`]) — the scheduler orders
//!    clang modules for Swift first, Swift emits the header, dependent
//!    `ObjC` TUs after (A1), and a `-Swift.h` change invalidates exactly
//!    the including TUs (A3).
//! 2. **Framework headers through a VFS overlay** — public and private
//!    headers and the module map resolve through a deterministic
//!    `-ivfsoverlay` mapping of the virtual `MyKit.framework` tree onto
//!    the repo's source layout (A2): no copy actions, byte-identical
//!    overlay at every checkout root (relative `external-contents`
//!    resolved against the overlay file's own repo-relative directory).
//! 3. **Module-name sanitization** — the identifier modifier maps a
//!    target name onto a valid Swift identifier ([`sanitize_module_name`]);
//!    the sanitized name is the `-module-name` and the build directory of
//!    the mixed plan.
//!
//! C++ interop modes and `-Xcc -std` propagation (A4) ride the swiftc
//! synthesis ([`crate::swift_compile_argv`]). FENCE (HM-43): no macros.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_cas::ActionKey;
use hbr_graph::Action;
use hbr_model::{Product, Target};

use crate::actions::{
    ClangAction, ClangUnit, CompileConfig, OverlayFile, PchUnit, SwiftHeaderInput, SwiftUnit,
    SwiftcAction, TuModuleInput, clang_action, module_actions, pch_action, swiftc_action,
    target_module_inputs,
};
use crate::clang::source_language;
use crate::error::{CompileError, CompileResult};
use crate::scan::ModuleScanGraph;
use crate::swift::parse_as_library;
use crate::target::{ObjectArtifact, expanded_settings, source_stem, swift_extension};

/// The module phase's products: the swift TU's module inputs plus the
/// phase-ordered PCM actions.
type ModulePhase = (Vec<TuModuleInput>, Vec<Arc<dyn Action>>);

/// The `ObjC` phase's products: the phase actions, the typed TU actions
/// and the object artifacts (the link inputs).
type ObjcPhase = (Vec<Arc<dyn Action>>, Vec<ClangAction>, Vec<ObjectArtifact>);

/// One generated `ObjC` interface header artifact: the repo-relative path
/// of the `-Swift.h` the swift module action emits and that action's key
/// (the A3 invalidation identity the including `ObjC` TUs carry).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeaderArtifact {
    /// The header path, repo-relative (`build/MyKit/MyKit-Swift.h`).
    pub path: String,
    /// The key of the swift module action that produces the header.
    pub key: ActionKey,
}

/// One phase of a mixed-target plan (HM-43 A1): the actions execute in
/// phase order — the clang module PCM builds the swift half consumes
/// ([`MixedPhaseKind::Modules`]), the swift module compile that emits the
/// `-Swift.h` ([`MixedPhaseKind::Swift`]), and the dependent `ObjC` TUs
/// ([`MixedPhaseKind::ObjC`]).
#[derive(Clone)]
pub struct MixedPhase {
    /// Which phase this is.
    pub kind: MixedPhaseKind,
    /// The actions of the phase, in declaration order.
    pub actions: Vec<Arc<dyn Action>>,
}

/// The kind of one mixed-plan phase (the A1 ordering contract).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixedPhaseKind {
    /// The clang module PCM builds the swift half consumes (first).
    Modules,
    /// The swift module compile that emits the `-Swift.h` (second).
    Swift,
    /// The `ObjC` translation units, after the header exists (third).
    ObjC,
}

impl MixedPhaseKind {
    /// The stable phase name (`"modules"`, `"swift"`, `"objc"`).
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            MixedPhaseKind::Modules => "modules",
            MixedPhaseKind::Swift => "swift",
            MixedPhaseKind::ObjC => "objc",
        }
    }
}

/// The typed result of the mixed-target lowering (HM-43): the phase-ordered
/// actions plus the declared object artifacts the link stage consumes.
#[derive(Clone)]
pub struct MixedTargetPlan {
    /// The phases in execution order (A1): modules, swift, `ObjC` — a
    /// phase with no actions is omitted (an `ObjC`-only target has no
    /// Swift phase).
    pub phases: Vec<MixedPhase>,
    /// The declared object artifacts, in phase order (the link inputs).
    pub objects: Vec<ObjectArtifact>,
    /// The generated `ObjC` interface header, when the plan emits one.
    pub objc_header: Option<HeaderArtifact>,
    /// The VFS overlay the target's compiles consume, when the target is
    /// framework-style (A2).
    pub overlay: Option<OverlayFile>,
    /// The typed swift module action, when the target has a swift half
    /// (the argv-, key- and header-level consumers).
    swift: Option<SwiftcAction>,
    /// The typed `ObjC` translation-unit actions (the PCH is not a TU and
    /// stays phase-only).
    clang: Vec<ClangAction>,
}

impl std::fmt::Debug for MixedTargetPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut debug = f.debug_struct("MixedTargetPlan");
        debug.field(
            "phases",
            &self
                .phases
                .iter()
                .map(|phase| {
                    (
                        phase.kind.as_str(),
                        phase
                            .actions
                            .iter()
                            .map(|a| a.id().to_string())
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>(),
        );
        debug
            .field(
                "objects",
                &self
                    .objects
                    .iter()
                    .map(|o| o.path.as_str())
                    .collect::<Vec<_>>(),
            )
            .field("objc_header", &self.objc_header)
            .field("overlay", &self.overlay.as_ref().map(|o| o.path.as_str()))
            .field("swift", &self.swift.as_ref().map(|a| a.id().to_string()))
            .field(
                "clang",
                &self
                    .clang
                    .iter()
                    .map(|a| a.id().to_string())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl MixedTargetPlan {
    /// Every action of the plan, in phase order (the graph assembly order).
    #[must_use]
    pub fn actions(&self) -> Vec<Arc<dyn Action>> {
        self.phases
            .iter()
            .flat_map(|phase| phase.actions.iter().cloned())
            .collect()
    }

    /// The typed swift module action, when the target has a swift half
    /// (the argv-, key- and header-level consumers).
    #[must_use]
    pub fn swift(&self) -> Option<&SwiftcAction> {
        self.swift.as_ref()
    }

    /// The typed `ObjC` translation-unit actions (the PCH is not a TU).
    #[must_use]
    pub fn clang_units(&self) -> &[ClangAction] {
        &self.clang
    }
}

/// Maps a target name onto a valid Swift identifier (HM-43 Scope: "module-
/// name sanitization via the identifier modifier"): every character outside
/// `[A-Za-z0-9_]` becomes `_`, a leading digit is prefixed with `_`, and an
/// empty name becomes `_`. A name that is already a valid identifier passes
/// through unchanged, so the mapping is idempotent.
#[must_use]
pub fn sanitize_module_name(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            out.push(c);
        } else {
            out.push('_');
        }
    }
    if out.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        out.insert(0, '_');
    }
    if out.is_empty() {
        out.push('_');
    }
    out
}

/// Computes one repo-relative path from another's directory (the VFS
/// overlay contract): `from` and `to` are `/`-separated repo-relative
/// paths; the result walks out of `from`'s directory (`../`) and back down
/// to `to`, so the overlay bytes never embed the checkout root (A2).
fn relative_to(from_dir: &str, to: &str) -> String {
    let from_parts: Vec<&str> = from_dir.split('/').filter(|p| !p.is_empty()).collect();
    let to_parts: Vec<&str> = to.split('/').filter(|p| !p.is_empty()).collect();
    let common = from_parts
        .iter()
        .zip(to_parts.iter())
        .take_while(|(a, b)| a == b)
        .count();
    let mut out = String::new();
    for _ in common..from_parts.len() {
        out.push_str("../");
    }
    out.push_str(&to_parts[common..].join("/"));
    if out.is_empty() {
        out.push_str("./");
    }
    out
}

/// Renders the deterministic VFS overlay for one framework target (HM-43
/// A2): the virtual `<framework>.framework` tree — `Headers/` for the
/// public headers, `PrivateHeaders/` for the `PrivateHeaders/`-classified
/// ones, `Modules/module.modulemap` for the module map — maps every entry
/// onto its REPO location through relative `external-contents` (resolved
/// by the consumer against the overlay file's own directory, so the bytes
/// are identical at every checkout root and no header is copied).
///
/// The overlay file's destination is `<overlay_dir>/vfs.overlay.yaml`; the
/// rendered JSON is a pure function of the inputs (sorted keys, sorted
/// contents) and carries no absolute path.
///
/// # Errors
///
/// [`CompileError::DepPathOutside`] when a header path cannot become a
/// repo-relative token (the overlay only maps in-root paths).
pub fn framework_vfs_overlay(
    framework_name: &str,
    overlay_dir: &str,
    headers: &[String],
) -> CompileResult<OverlayFile> {
    let path = format!("{overlay_dir}/vfs.overlay.yaml");
    let mut public: Vec<(String, String)> = Vec::new();
    let mut private: Vec<(String, String)> = Vec::new();
    let mut module_map: Option<(String, String)> = None;
    for header in headers {
        let name = Path::new(header)
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| CompileError::DepPathOutside {
                path: header.clone(),
            })?;
        let mapped = (name.to_owned(), relative_to(overlay_dir, header));
        if name == "module.modulemap" {
            module_map = Some(mapped);
        } else if header.contains("PrivateHeaders/") || header.starts_with("PrivateHeaders/") {
            private.push(mapped);
        } else {
            public.push(mapped);
        }
    }
    let file_entry = |(name, external): &(String, String)| {
        serde_json::json!({
            "name": name,
            "type": "file",
            "external-contents": external,
            "use-external-name": false,
        })
    };
    let directory = |name: &str, entries: Vec<serde_json::Value>| serde_json::json!({ "name": name, "type": "directory", "contents": entries });
    let mut contents = Vec::new();
    if !public.is_empty() {
        contents.push(directory(
            "Headers",
            public.iter().map(file_entry).collect(),
        ));
    }
    if let Some(map) = &module_map {
        contents.push(directory("Modules", vec![file_entry(map)]));
    }
    if !private.is_empty() {
        contents.push(directory(
            "PrivateHeaders",
            private.iter().map(file_entry).collect(),
        ));
    }
    let overlay = serde_json::json!({
        "version": 0,
        "case-sensitive": false,
        "roots": [{
            "name": format!("{framework_name}.framework"),
            "type": "directory",
            "external-contents": ".",
            "contents": contents,
        }],
    });
    Ok(OverlayFile {
        path,
        content: serde_json::to_string(&overlay)
            .unwrap_or_else(|e| format!("{{\"__invalid__\": \"{e}\"}}")),
    })
}

/// Partitions the target's sources into the swift and clang halves (the
/// mixed lowering's inputs; the plan's phase structure derives from the
/// two lists).
fn source_partition(target: &Target) -> (Vec<String>, Vec<String>) {
    let swift = target
        .sources
        .iter()
        .filter(|s| swift_extension(s))
        .cloned()
        .collect();
    let objc = target
        .sources
        .iter()
        .filter(|s| source_language(s).is_some())
        .cloned()
        .collect();
    (swift, objc)
}

/// Validates the bridging header (HM-43 Scope line 1): it needs swift
/// sources on the target (`HBR-0619` otherwise) and it must be a header
/// (`HBR-0609` otherwise). `None` when the target declares none.
fn validated_bridging_header(
    settings: &BTreeMap<String, String>,
    swift_sources: &[String],
    target: &Target,
) -> CompileResult<Option<String>> {
    let Some(bridging) = settings.get("SWIFT_OBJC_BRIDGING_HEADER") else {
        return Ok(None);
    };
    if swift_sources.is_empty() {
        return Err(CompileError::MixedTargetInvalid {
            detail: format!(
                "{} declares SWIFT_OBJC_BRIDGING_HEADER but carries no swift sources",
                target.name
            ),
        });
    }
    if Path::new(bridging)
        .extension()
        .and_then(|extension| extension.to_str())
        != Some("h")
    {
        return Err(CompileError::SourceUnsupported {
            path: bridging.clone(),
        });
    }
    Ok(Some(bridging.clone()))
}

/// The generated `ObjC` interface header name: an explicit
/// `SWIFT_OBJC_INTERFACE_HEADER_NAME` wins; a MIXED target (both swift and
/// `ObjC` sources) gets the deterministic default `<module>-Swift.h`
/// injected into the swift settings (A1: the swift module emits the header
/// its `ObjC` TUs include). Returns the effective swift settings and the
/// header file name.
fn interface_header_settings(
    settings: &BTreeMap<String, String>,
    swift_sources: &[String],
    objc_sources: &[String],
    module: &str,
) -> (BTreeMap<String, String>, Option<String>) {
    let mut swift_settings = settings.clone();
    match settings.get("SWIFT_OBJC_INTERFACE_HEADER_NAME") {
        Some(name) if !name.is_empty() => (swift_settings, Some(name.clone())),
        _ if !swift_sources.is_empty() && !objc_sources.is_empty() => {
            let default = format!("{module}-Swift.h");
            swift_settings.insert(
                "SWIFT_OBJC_INTERFACE_HEADER_NAME".to_owned(),
                default.clone(),
            );
            (swift_settings, Some(default))
        }
        _ => (swift_settings, None),
    }
}

/// The deployment tuple the mixed factories synthesize argv from: the
/// setting's `MACOSX_DEPLOYMENT_TARGET` wins over the model's `min_os`, and
/// the platform is the target's primary one (the single-language lowering's
/// derivation).
fn deployment(
    settings: &BTreeMap<String, String>,
    target: &Target,
) -> CompileResult<(String, String)> {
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
    Ok((platform, min_os))
}

/// The module phase (HM-43: "clang modules for Swift first"): the direct
/// built scan-graph deps of the target's module, closed over their own
/// module deps, plus the [`TuModuleInput`] wiring the swift TU consumes.
///
/// # Errors
///
/// As [`module_actions`] (the table merge, the topological waves, the
/// fail-closed scan errors).
fn module_phase(
    config: &CompileConfig,
    graph: &ModuleScanGraph,
    module: &str,
) -> CompileResult<ModulePhase> {
    let module_inputs = target_module_inputs(config, graph, module)?;
    let table = module_actions(config, &[graph])?;
    let mut by_id: BTreeMap<String, crate::actions::ModuleBuildAction> = table
        .into_iter()
        .map(|action| (action.id().as_str().to_owned(), action))
        .collect();
    let mut wanted: Vec<String> = module_inputs
        .iter()
        .map(|input| format!("module:{}", input.name))
        .collect();
    let mut chosen: BTreeMap<String, crate::actions::ModuleBuildAction> = BTreeMap::new();
    while let Some(id) = wanted.pop() {
        if chosen.contains_key(&id) {
            continue;
        }
        if let Some(action) = by_id.remove(&id) {
            wanted.extend(action.deps().iter().map(|dep| dep.as_str().to_owned()));
            chosen.insert(id, action);
        }
    }
    let actions = chosen
        .into_values()
        .map(|action| Arc::new(action) as Arc<dyn Action>)
        .collect();
    Ok((module_inputs, actions))
}

/// The unit-level include scan (the A3 wiring predicate): `true` when the
/// TU source text references the generated header name.
fn includes_swift_header(source_text: &str, header_name: Option<&str>) -> bool {
    header_name.is_some_and(|name| source_text.contains(name))
}

/// The PCH action's output path, for the units' [`crate::actions::PchInput`]
/// wiring (the PCH argv carries the repo-relative output right after `-o`).
fn action_out_path(action: &crate::actions::PchAction) -> String {
    let argv = action.argv();
    argv.iter()
        .position(|element| element == "-o")
        .and_then(|index| argv.get(index + 1))
        .cloned()
        .unwrap_or_default()
}

/// Lowers the target's prefix header into one PCH action under the mixed
/// plan's `build/<module>/` layout (HM-24 A4 semantics reused): the honest
/// subset is C headers — anything else is a typed rejection, never a
/// silent skip.
///
/// # Errors
///
/// As [`pch_action`](crate::pch_action).
fn mixed_pch(
    config: &CompileConfig,
    settings: &BTreeMap<String, String>,
    module: &str,
    platform: &str,
    min_os: &str,
    overlay: Option<OverlayFile>,
) -> CompileResult<Option<crate::actions::PchAction>> {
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
    let unit = PchUnit {
        module_name: module.to_owned(),
        prefix_header: prefix_header.clone(),
        headers: Vec::new(),
        out_pch: format!("build/{module}/{stem}.pch"),
        dep_file: format!("build/{module}/{stem}.pch.d"),
        platform: platform.to_owned(),
        min_os: min_os.to_owned(),
        settings: settings.clone(),
        overlay,
    };
    Ok(Some(pch_action(config, &unit)?))
}

/// The `ObjC` phase's shared context (the mixed plan's already-derived
/// nouns, bundled to keep the lowering's argument surface small).
struct ObjcContext<'a> {
    /// The expanded target settings every TU argv synthesizes from.
    settings: &'a BTreeMap<String, String>,
    /// The sanitized module name (the `build/<module>/` layout root).
    module: &'a str,
    /// The canonical platform name.
    platform: &'a str,
    /// The minimum deployment OS.
    min_os: &'a str,
    /// The generated header file name, when the plan emits one.
    header_name: Option<&'a str>,
    /// The typed swift module action, when the target has a swift half.
    swift: Option<&'a SwiftcAction>,
    /// The VFS overlay the TUs load, when the target is framework-style.
    overlay: Option<OverlayFile>,
}

/// Lowers the `ObjC` phase: the PCH first (the units' key input), then one
/// TU per clang source — each TU whose source text includes the generated
/// header carries the swift action as a graph dep and key (A3). Returns
/// the phase actions, the typed TU actions and the object artifacts.
///
/// # Errors
///
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) when a TU source cannot
/// be read for the include scan; [`CompileError::SourceUnsupported`]
/// (`HBR-0609`) for a non-`.h` prefix header; [`CompileError::KeyInvalid`]
/// (`HBR-0608`) as for [`clang_action`].
fn objc_phase(
    config: &CompileConfig,
    target: &Target,
    context: &ObjcContext<'_>,
) -> CompileResult<ObjcPhase> {
    let ObjcContext {
        settings,
        module,
        platform,
        min_os,
        header_name,
        swift,
        overlay,
    } = context;
    let root = &config.root;
    let objc_sources: Vec<String> = target
        .sources
        .iter()
        .filter(|s| source_language(s).is_some())
        .cloned()
        .collect();
    let pch = mixed_pch(
        config,
        settings,
        module,
        platform,
        min_os,
        (*overlay).clone(),
    )?;
    let mut actions: Vec<Arc<dyn Action>> = Vec::new();
    let mut typed: Vec<ClangAction> = Vec::new();
    let mut objects: Vec<ObjectArtifact> = Vec::new();
    if let Some(pch) = &pch {
        actions.push(Arc::new(pch.clone()) as Arc<dyn Action>);
    }
    for source in &objc_sources {
        let stem = source_stem(source);
        let bytes =
            std::fs::read(root.join(source)).map_err(|error| CompileError::SourceUnreadable {
                path: source.clone(),
                detail: error.to_string(),
            })?;
        let text = String::from_utf8_lossy(&bytes);
        let swift_header = match (swift, header_name) {
            (Some(action), Some(name)) if includes_swift_header(&text, Some(name)) => {
                Some(SwiftHeaderInput {
                    path: format!("build/{module}/{name}"),
                    key: action.key(),
                    module: (*module).to_owned(),
                })
            }
            _ => None,
        };
        let unit = ClangUnit {
            module_name: (*module).to_owned(),
            source: source.clone(),
            headers: Vec::new(),
            settings: (*settings).clone(),
            pch: pch.as_ref().map(|action| crate::actions::PchInput {
                path: action_out_path(action),
                key: action.key(),
            }),
            out_object: format!("build/{module}/{stem}.o"),
            dep_file: format!("build/{module}/{stem}.d"),
            platform: (*platform).to_owned(),
            min_os: (*min_os).to_owned(),
            modules: Vec::new(),
            swift_header,
            overlay: (*overlay).clone(),
        };
        let action = clang_action(config, &unit)?;
        objects.push(ObjectArtifact {
            path: unit.out_object.clone(),
            key: action.key(),
            module_bundle: false,
        });
        typed.push(action.clone());
        actions.push(Arc::new(action) as Arc<dyn Action>);
    }
    Ok((actions, typed, objects))
}

/// Lowers a mixed `ObjC`/Swift target into its phase-ordered compile plan
/// (HM-43 A1): the clang module PCM builds the swift half consumes (when a
/// scan graph is available), the ONE swift module action (which emits the
/// generated `-Swift.h` for a mixed target — the plan injects the default
/// `<module>-Swift.h` name when the target declares no explicit
/// `SWIFT_OBJC_INTERFACE_HEADER_NAME`), and the `ObjC` TUs — each of which
/// that includes the generated header carries the swift action as a graph
/// dep and key ([`SwiftHeaderInput`], A3). The bridging header
/// (`SWIFT_OBJC_BRIDGING_HEADER`) rides the swift module's key inputs; a
/// bridging header without swift sources refuses `HBR-0619`, a non-`.h`
/// bridging header refuses `HBR-0609`. A framework target with declared
/// headers resolves them through the deterministic VFS overlay (A2) —
/// never through copy actions. The module name is the sanitized identifier
/// ([`sanitize_module_name`]); every output rides the `build/<module>/`
/// layout.
///
/// # Errors
///
/// [`CompileError::MixedTargetInvalid`] (`HBR-0619`) when the target
/// carries a bridging header without swift sources;
/// [`CompileError::SourceUnsupported`] (`HBR-0609`) for a non-`.h`
/// bridging header or an unknown source type;
/// [`CompileError::SettingUnresolved`] (`HBR-0610`) when a setting fails
/// to expand; [`CompileError::SourceUnreadable`] (`HBR-0601`) when a TU
/// source is unreadable for the include scan; [`CompileError::KeyInvalid`]
/// (`HBR-0608`) and the module-table errors as for the underlying
/// factories.
pub fn mixed_target_plan(
    config: &CompileConfig,
    target: &Target,
    graph: Option<&ModuleScanGraph>,
) -> CompileResult<MixedTargetPlan> {
    let settings = expanded_settings(config, target)?;
    let (swift_sources, objc_sources) = source_partition(target);
    let module = sanitize_module_name(&target.name);
    let bridging = validated_bridging_header(&settings, &swift_sources, target)?;
    let (swift_settings, header_name) =
        interface_header_settings(&settings, &swift_sources, &objc_sources, &module);
    let (platform, min_os) = deployment(&settings, target)?;

    // Framework-style headers resolve through the deterministic VFS
    // overlay (A2) — no copy actions exist anywhere in the plan.
    let overlay = if target.product == Product::Framework && !target.headers.is_empty() {
        Some(framework_vfs_overlay(
            &target.name,
            &format!("build/{module}"),
            &target.headers,
        )?)
    } else {
        None
    };

    let mut phases: Vec<MixedPhase> = Vec::new();
    let mut objects: Vec<ObjectArtifact> = Vec::new();

    // Phase 1 — the clang module PCM builds the swift half consumes (the
    // plan row: "clang modules for Swift first").
    let mut module_inputs: Vec<TuModuleInput> = Vec::new();
    if let Some(graph) = graph {
        let (inputs, actions) = module_phase(config, graph, &module)?;
        module_inputs = inputs;
        if !actions.is_empty() {
            phases.push(MixedPhase {
                kind: MixedPhaseKind::Modules,
                actions,
            });
        }
    }

    // Phase 2 — the swift module compile, emitting the generated header. A
    // swift factory error fails the whole plan (the same semantics as the
    // single-language lowering: never a partial target).
    let swift_action: Option<SwiftcAction> = if swift_sources.is_empty() {
        None
    } else {
        let action = swiftc_action(
            config,
            &SwiftUnit {
                swift_module_deps: Vec::new(),
                module_name: module.clone(),
                sources: swift_sources.clone(),
                module_map: graph.map(|_| "build/modules/module-map.json".to_owned()),
                imported_modules: Vec::new(),
                min_os: min_os.clone(),
                platform: platform.clone(),
                settings: swift_settings.clone(),
                parse_as_library: parse_as_library(target.product),
                num_threads: None,
                module_inputs: module_inputs.clone(),
                bridging_header: bridging.clone(),
                overlay: overlay.clone(),
                macro_plugins: Vec::new(),
                // HM-25 A1: the target's direct swift-module deps lead the
                // `-I` search path (the same rule the single-language
                // lowering applies).
                swift_module_deps: target
                    .deps
                    .iter()
                    .filter(|dependency| dependency.kind == hbr_model::DependencyKind::Target)
                    .map(|dependency| dependency.name.clone())
                    .collect(),
            },
        )?;
        objects.extend(action.objects().iter().map(|path| ObjectArtifact {
            path: path.clone(),
            key: action.key(),
            module_bundle: true,
        }));
        phases.push(MixedPhase {
            kind: MixedPhaseKind::Swift,
            actions: vec![Arc::new(action.clone()) as Arc<dyn Action>],
        });
        Some(action)
    };
    let objc_header = swift_action.as_ref().and_then(|action| {
        action.objc_header_path().map(|path| HeaderArtifact {
            path: path.to_owned(),
            key: action.key(),
        })
    });

    // Phase 3 — the `ObjC` TUs, after the header exists (A3).
    let objc_context = ObjcContext {
        settings: &settings,
        module: &module,
        platform: &platform,
        min_os: &min_os,
        header_name: header_name.as_deref(),
        swift: swift_action.as_ref(),
        overlay: overlay.clone(),
    };
    let (objc_actions, clang_typed, objc_objects) = objc_phase(config, target, &objc_context)?;
    objects.extend(objc_objects);
    if !objc_actions.is_empty() {
        phases.push(MixedPhase {
            kind: MixedPhaseKind::ObjC,
            actions: objc_actions,
        });
    }
    Ok(MixedTargetPlan {
        phases,
        objects,
        objc_header,
        overlay,
        swift: swift_action,
        clang: clang_typed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_module_name_is_idempotent_and_deterministic() {
        assert_eq!(sanitize_module_name("MyKit"), "MyKit");
        assert_eq!(sanitize_module_name("MyKit"), sanitize_module_name("MyKit"));
        assert_eq!(sanitize_module_name("My_Kit"), "My_Kit");
        assert_eq!(sanitize_module_name("a-b-c"), "a_b_c");
        assert_eq!(sanitize_module_name("__x"), "__x");
    }

    #[test]
    fn relative_to_walks_out_and_back_without_absolute_paths() {
        assert_eq!(
            relative_to("build/MyKit", "Sources/MyKit/Headers/MyKit.h"),
            "../../Sources/MyKit/Headers/MyKit.h"
        );
        assert_eq!(relative_to("build", "Sources/a.h"), "../Sources/a.h");
        assert_eq!(
            relative_to("Sources/MyKit", "Sources/MyKit/Headers/a.h"),
            "Headers/a.h"
        );
        assert!(!relative_to("build/MyKit", "Sources/MyKit/Headers/a.h").starts_with('/'));
    }

    #[test]
    fn the_include_scan_is_a_plain_text_predicate() {
        assert!(includes_swift_header(
            "#import \"MyKit-Swift.h\"\n",
            Some("MyKit-Swift.h")
        ));
        assert!(!includes_swift_header(
            "#import <Foundation/Foundation.h>\n",
            Some("MyKit-Swift.h")
        ));
        assert!(!includes_swift_header("#import anything\n", None));
    }
}
