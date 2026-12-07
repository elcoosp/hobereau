//! The model-consumption entry point (docs/ARCHITECTURE.md §5.6: "the
//! graph, compile, link and bundle crates consume ONLY the model"): one
//! compile action per [`Target`] source, routed by file extension.

use std::path::Path;
use std::sync::Arc;

use hbr_graph::Action;
use hbr_model::Target;

use crate::actions::{
    CLANG_EXTENSIONS, ClangUnit, CompileConfig, SwiftUnit, clang_action, swiftc_action,
};
use crate::error::{CompileError, CompileResult};

/// Builds the per-source compile actions for a canonical [`Target`]:
/// `.swift` files lower into [`swiftc_action`] units, `.c`/`.cc`/`.cpp`/
/// `.m`/`.mm` into [`clang_action`] units, and every other file type fails
/// closed with `HBR-0609` (§1 non-goals: "delegate or reject with a typed
/// diagnostic; never silently skip"). Actions come back sorted by id.
///
/// Sources have no header inputs yet — on the first build only the source
/// digests are known; callers re-plan with `.d`-normalized header inputs
/// ([`normalize_depfile`](crate::normalize_depfile)) to pick up header
/// invalidation (A1). Output paths follow the deterministic
/// `build/<target>/…` layout.
///
/// # Errors
///
/// [`CompileError::SourceUnsupported`] (`HBR-0609`) for unknown file types;
/// [`CompileError::SourceUnreadable`] (`HBR-0601`) /
/// [`CompileError::KeyInvalid`] (`HBR-0608`) as for the underlying
/// factories.
pub fn target_compile_actions(
    config: &CompileConfig,
    target: &Target,
) -> CompileResult<Vec<Arc<dyn Action>>> {
    let swift_sources: Vec<String> = target
        .sources
        .iter()
        .filter(|s| swift_extension(s))
        .cloned()
        .collect();
    let mut actions: Vec<Arc<dyn Action>> = Vec::with_capacity(target.sources.len());
    for source in &target.sources {
        if let Some(stem) = clang_stem(source) {
            let unit = ClangUnit {
                module_name: target.name.clone(),
                source: source.clone(),
                headers: Vec::new(),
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
                min_os: target.min_os.clone(),
            };
            actions.push(Arc::new(clang_action(config, &unit)?));
        } else if swift_extension(source) {
            let unit = SwiftUnit {
                module_name: target.name.clone(),
                module_sources: swift_sources.clone(),
                source: source.clone(),
                module_map: None,
                imported_modules: Vec::new(),
                min_os: target.min_os.clone(),
            };
            actions.push(Arc::new(swiftc_action(config, &unit)?));
        } else {
            return Err(CompileError::SourceUnsupported {
                path: source.clone(),
            });
        }
    }
    actions.sort_by_key(|action| action.id());
    Ok(actions)
}

/// The extension-stripped path of a clang-compilable source, or `None`.
/// Extension checks go through `Path::extension` (the suffix compare is
/// what `clippy::case_sensitive_file_extension_comparisons` guards).
fn clang_stem(source: &str) -> Option<String> {
    let extension = Path::new(source).extension()?.to_str()?;
    if !CLANG_EXTENSIONS.contains(&extension) {
        return None;
    }
    source
        .strip_suffix(extension)
        .map(|stem| stem.trim_end_matches('.').to_owned())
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
    fn clang_stem_covers_the_phase_1_extension_set() {
        assert_eq!(clang_stem("src/a.c"), Some("src/a".to_owned()));
        assert_eq!(clang_stem("src/a.mm"), Some("src/a".to_owned()));
        assert_eq!(clang_stem("src/a.swift"), None);
        assert_eq!(clang_stem("src/a.storyboard"), None);
    }
}
