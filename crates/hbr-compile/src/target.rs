//! The model-consumption entry point (Architecture v2 A.5: "the graph,
//! compile, link and bundle crates consume ONLY the model"): one compile
//! action per [`Target`] source, routed by file extension, plus the
//! settings-driven expansion and the prefix-header PCH lowering (HM-24).

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_graph::Action;
use hbr_model::Target;

use crate::actions::{
    ClangUnit, CompileConfig, PchInput, PchUnit, clang_action, pch_action, swiftc_action,
};
use crate::actions::{PchAction, SwiftUnit};
use crate::clang::source_language;
use crate::error::{CompileError, CompileResult};

/// The C-family settings the factory synthesizes argv from (HM-24 scope):
/// the closed set this crate maps onto clang flags. Anything else in the
/// stack is other milestones' surface and stays untouched.
const KNOWN_SETTINGS: [&str; 11] = [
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
];

/// The effective settings stack for one target: the caller-composed stack
/// when [`CompileConfig`] carries one, otherwise the target's own settings
/// layer (the callers without a project; conditional assignments resolve
/// with all condition parameters absent — the `stack.resolve` contract).
fn effective_stack(config: &CompileConfig, target: &Target) -> hbr_model::SettingsStack {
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
fn expanded_settings(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<BTreeMap<String, String>> {
    let stack = effective_stack(config, target);
    let mut out = BTreeMap::new();
    for name in KNOWN_SETTINGS {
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

/// Builds the per-source compile actions for a canonical [`Target`]:
/// `.swift` files lower into [`swiftc_action`] units, `.c`/`.cc`/`.cpp`/
/// `.m`/`.mm` into [`clang_action`] units, and every other file type fails
/// closed with `HBR-0609` (§1 non-goals: "delegate or reject with a typed
/// diagnostic; never silently skip"). Actions come back sorted by id.
///
/// The target's expanded settings (HM-24: the known C-family set resolved
/// through the effective stack) drive the clang argv synthesis. A target
/// whose settings declare `GCC_PREFIX_HEADER` lowers one extra
/// [`pch_action`] per target; every clang unit of the target loads the
/// `.pch` and embeds the PCH action key, so the prefix header and its
/// includes invalidate exactly the dependents (HM-24 A4).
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
/// expand; [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for the underlying
/// factories.
pub fn target_compile_actions(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<Vec<Arc<dyn Action>>> {
    let settings = expanded_settings(config, target)?;
    let min_os = settings
        .get("MACOSX_DEPLOYMENT_TARGET")
        .cloned()
        .unwrap_or_else(|| target.min_os.clone());

    // The prefix header lowers one PCH action per target (HM-24 A4); the
    // PCH's key is embedded into every clang unit's key.
    let mut pch: Option<PchAction> = None;
    if let Some(prefix_header) = settings.get("GCC_PREFIX_HEADER") {
        // The honest subset: C headers. Anything else is a typed
        // rejection, never a silent skip.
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
        let platform = target
            .primary_platform()
            .ok_or(CompileError::KeyInvalid {
                detail: format!("target {} declares no platform to compile for", target.name),
            })?
            .as_str()
            .to_owned();
        let pch_unit = PchUnit {
            module_name: target.name.clone(),
            prefix_header: prefix_header.clone(),
            headers: Vec::new(),
            out_pch: format!("build/{}/{}.pch", target.name, stem),
            dep_file: format!("build/{}/{}.pch.d", target.name, stem),
            platform,
            min_os: min_os.clone(),
            settings: settings.clone(),
        };
        pch = Some(pch_action(config, &pch_unit)?);
    }

    let swift_sources: Vec<String> = target
        .sources
        .iter()
        .filter(|s| swift_extension(s))
        .cloned()
        .collect();
    let mut actions: Vec<Arc<dyn Action>> = Vec::with_capacity(target.sources.len());
    for source in &target.sources {
        if clang_source(source) {
            let stem = source_stem(source);
            let unit = ClangUnit {
                module_name: target.name.clone(),
                source: source.clone(),
                headers: Vec::new(),
                settings: settings.clone(),
                pch: pch.as_ref().map(|action| PchInput {
                    path: action_out_path(action),
                    key: action.key(),
                }),
                out_object: format!("build/{}/{stem}.o", target.name),
                dep_file: format!("build/{}/{stem}.d", target.name),
                platform: target
                    .primary_platform()
                    .ok_or(CompileError::KeyInvalid {
                        detail: format!(
                            "target {} declares no platform to compile for",
                            target.name
                        ),
                    })?
                    .as_str()
                    .to_owned(),
                min_os: min_os.clone(),
            };
            actions.push(Arc::new(clang_action(config, &unit)?));
        } else if swift_extension(source) {
            let unit = SwiftUnit {
                module_name: target.name.clone(),
                module_sources: swift_sources.clone(),
                source: source.clone(),
                module_map: None,
                imported_modules: Vec::new(),
                min_os: min_os.clone(),
            };
            actions.push(Arc::new(swiftc_action(config, &unit)?));
        } else {
            return Err(CompileError::SourceUnsupported {
                path: source.clone(),
            });
        }
    }
    if let Some(pch_action) = pch {
        actions.push(Arc::new(pch_action));
    }
    actions.sort_by_key(|action| action.id());
    Ok(actions)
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

/// `true` when the source routes to clang (the HM-24 language set).
fn clang_source(source: &str) -> bool {
    source_language(source).is_some()
}

/// The extension-stripped source path, for the deterministic output names.
fn source_stem(source: &str) -> String {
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
fn swift_extension(source: &str) -> bool {
    Path::new(source)
        .extension()
        .is_some_and(|extension| extension == "swift")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_routing_covers_the_phase_1_extension_set() {
        assert!(clang_source("src/a.c"));
        assert!(clang_source("src/a.mm"));
        assert!(!clang_source("src/a.swift"));
        assert!(!clang_source("src/a.storyboard"));
        assert_eq!(source_stem("src/a.c"), "src/a");
    }
}
