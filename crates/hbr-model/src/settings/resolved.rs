//! The resolved-settings snapshot (HM-39): the "resolved values" half of
//! the build-settings parity contract — every requested key fully
//! expanded through the canonical [`super::target_settings_stack`] for
//! one project/target/context.
//!
//! HM-39's goal: "compare resolved settings with `xcodebuild
//! -showBuildSettings -json` captures, checked in as fixtures so Linux
//! T2 enforces parity." The parity engine (`xtask::oracle`) resolves the
//! captured key set through this seam; a key the stack does not define
//! is *absent* from the returned map — the engine must be able to
//! distinguish "ours does not define the key" (a mismatch state) from an
//! empty value, so no key is ever defaulted.

use std::collections::BTreeMap;

use crate::error::ModelResult;
use crate::project::Project;
use crate::target::Target;

use super::builtins::SettingsContext;
use super::target_settings_stack;

/// Resolves every key in `keys` through the canonical settings stack for
/// `project`/`target` under `context` (conditionals match against its
/// `sdk`/`arch`) with the caller's `cli` layer on top. The returned map
/// carries exactly the keys that resolved — an undefined key is absent,
/// never an empty string. Keys are processed in sorted order so the
/// resolution (and any diagnostic it raises) is deterministic.
///
/// # Errors
///
/// The same typed diagnostics as
/// [`super::SettingsStack::resolve_for`]: [`crate::ModelError::SettingsExpansion`]
/// (`HBR-0402`) for an unknown variable encountered inside an expansion,
/// [`crate::ModelError::SettingsModifierUnknown`] (`HBR-0413`) for an
/// unsupported modifier, [`crate::ModelError::SettingsCycle`]
/// (`HBR-0414`) for an expansion cycle,
/// [`crate::ModelError::SettingsConditionInvalid`] (`HBR-0415`) for an
/// invalid conditional key on the lookup path.
pub fn resolved_settings(
    project: &Project,
    target: &Target,
    context: &SettingsContext,
    cli: &BTreeMap<String, String>,
    keys: &[String],
) -> ModelResult<BTreeMap<String, String>> {
    let stack = target_settings_stack(project, target, context, cli);
    let mut resolved = BTreeMap::new();
    for key in keys.iter().collect::<std::collections::BTreeSet<_>>() {
        if let Some(value) = stack.resolve_for(key.as_str(), context)? {
            resolved.insert(key.clone(), value);
        }
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::Platform;
    use crate::product::Product;

    #[test]
    fn the_builtin_chain_fully_expands() {
        let project = Project::new("P");
        let target = Target::new("T", Product::Application, Vec::new());
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        let resolved = resolved_settings(
            &project,
            &target,
            &context,
            &BTreeMap::new(),
            &["BUILT_PRODUCTS_DIR".to_owned()],
        )
        .expect("the chain resolves");
        assert_eq!(
            resolved.get("BUILT_PRODUCTS_DIR").map(String::as_str),
            Some(".hobereau/build/Debug"),
            "BUILT_PRODUCTS_DIR = $(CONFIGURATION_BUILD_DIR) = $(BUILD_DIR)"
        );
    }

    #[test]
    fn undefined_keys_are_absent_not_empty() {
        let project = Project::new("P");
        let target = Target::new("T", Product::Application, Vec::new());
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        let resolved = resolved_settings(
            &project,
            &target,
            &context,
            &BTreeMap::new(),
            &["NEVER_DEFINED".to_owned()],
        )
        .expect("the resolution runs");
        assert!(!resolved.contains_key("NEVER_DEFINED"));
    }
}
