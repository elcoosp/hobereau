//! The layered build settings (HM-19): the ordered [`SettingsStack`] of
//! named [`SettingsLayer`]s, the full macro expansion (`$(VAR)`,
//! `${VAR}`, the documented modifiers, `$(inherited)`, recursive
//! expansion with the cycle guard — semantics pinned to the open-source
//! Swift Build sources, docs/adr/0016), conditional settings resolved by
//! specificity (`KEY[sdk=…][arch=…]`), the hermetic builtin settings
//! under `.hobereau/build` and the attributed settings catalog.
//!
//! The v1 crate carried a flat one-level `$(VAR)` / `$(VAR:identifier)`
//! subset (the HM-07 A2 contract); HM-19 is its planned refactor into
//! the stack A.6 describes: platform defaults, project, project
//! xcconfig, target, target xcconfig and CLI layers over the builtins.
//! The xcconfig *slots* exist (see [`layer_names`]) but parsing xcconfig
//! files stays fenced to HM-34 — callers with xcconfig-derived values
//! push those layers themselves.

pub(crate) mod builtins;
pub(crate) mod catalog;
pub(crate) mod condition;
pub(crate) mod expansion;
pub(crate) mod modifiers;
pub mod resolved;

pub use modifiers::swift_module_name;
pub use resolved::resolved_settings;

use std::collections::BTreeMap;

use crate::error::ModelResult;
use crate::platform::Platform;
use crate::project::Project;
use crate::target::Target;
pub use builtins::SettingsContext;
pub use catalog::{SettingSpec, SettingType, SettingsCatalog};
use expansion::Expander;

/// The canonical layer names, in ascending precedence order (the order
/// of [`CANONICAL_LAYERS`]).
pub mod layer_names {
    /// The catalog defaults for the platform (lowest precedence).
    pub const PLATFORM_DEFAULTS: &str = "platform-defaults";
    /// The hermetic builtin settings computed from the
    /// [`crate::SettingsContext`].
    pub const BUILTINS: &str = "builtins";
    /// The project's own settings (`Project::settings`).
    pub const PROJECT: &str = "project";
    /// The project xcconfig layer; populated by callers once HM-34
    /// exists (parsing is fenced out of HM-19).
    pub const PROJECT_XCCONFIG: &str = "project-xcconfig";
    /// The target's own settings (`Target::settings`).
    pub const TARGET: &str = "target";
    /// The target xcconfig layer; populated by callers once HM-34
    /// exists.
    pub const TARGET_XCCONFIG: &str = "target-xcconfig";
    /// The CLI/environment overrides (highest precedence).
    pub const CLI: &str = "cli";
}

/// The canonical layer order (HM-19 scope: "platform defaults, project,
/// project xcconfig, target, target xcconfig, CLI", with the builtins
/// slot between the platform defaults and the project).
pub const CANONICAL_LAYERS: [&str; 7] = [
    layer_names::PLATFORM_DEFAULTS,
    layer_names::BUILTINS,
    layer_names::PROJECT,
    layer_names::PROJECT_XCCONFIG,
    layer_names::TARGET,
    layer_names::TARGET_XCCONFIG,
    layer_names::CLI,
];

/// One named layer of build settings. Layers are pushed onto a
/// [`SettingsStack`] in ascending precedence — see [`CANONICAL_LAYERS`]
/// for the canonical order. Conditional assignments live in the map as
/// keys with bracket conditions (`"OTHER_LDFLAGS[sdk=macosx]"`) and
/// resolve at evaluation time.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsLayer {
    name: String,
    values: BTreeMap<String, String>,
}

impl SettingsLayer {
    /// Creates a layer from its name and settings.
    #[must_use]
    pub fn new(name: impl Into<String>, values: BTreeMap<String, String>) -> Self {
        SettingsLayer {
            name: name.into(),
            values,
        }
    }

    /// The layer name (`"project"`, `"target"`, …).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The layer's settings, keyed by setting name (conditional keys
    /// carry their bracket conditions).
    #[must_use]
    pub const fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }
}

/// The ordered build-settings stack: layers pushed in ascending
/// precedence; lookup and expansion resolve from the highest-pushed
/// layer downwards. Conditionals match against the
/// [`crate::SettingsContext`] passed to the `*_for` methods (the plain
/// [`Self::expand`] / [`Self::resolve`] evaluate with all condition
/// parameters absent, which matches only the `*` pattern).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsStack {
    layers: Vec<SettingsLayer>,
}

impl SettingsStack {
    /// Creates an empty stack.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Pushes a layer with the given name and values. Later pushes take
    /// precedence over earlier ones.
    pub fn push_layer(&mut self, name: impl Into<String>, values: BTreeMap<String, String>) {
        self.layers.push(SettingsLayer::new(name, values));
    }

    /// The pushed layers, in ascending precedence order.
    #[must_use]
    pub fn layers(&self) -> &[SettingsLayer] {
        &self.layers
    }

    /// The raw (unexpanded) value of `var` from the highest-precedence
    /// layer that defines it (plain keys only), or `None` when no layer
    /// defines it. Conditional assignments and expansion go through
    /// [`Self::resolve`].
    #[must_use]
    pub fn lookup(&self, var: &str) -> Option<&str> {
        self.layers
            .iter()
            .rev()
            .find_map(|layer| layer.values.get(var).map(String::as_str))
    }

    /// Expands macro references in `template` with all condition
    /// parameters absent (a missing `sdk`/`arch` matches only the `*`
    /// pattern).
    ///
    /// # Errors
    ///
    /// [`crate::ModelError::SettingsExpansion`] (`HBR-0402`) for an unknown
    /// variable, an unterminated reference or an exhausted depth cap;
    /// [`crate::ModelError::SettingsModifierUnknown`] (`HBR-0413`) for an
    /// unsupported modifier (HM-19 A2); [`crate::ModelError::SettingsCycle`]
    /// (`HBR-0414`) for an expansion cycle (HM-19 A5);
    /// [`crate::ModelError::SettingsConditionInvalid`] (`HBR-0415`) for an
    /// invalid conditional key encountered on the lookup path. Typed
    /// diagnostics all — never a panic.
    pub fn expand(&self, template: &str) -> ModelResult<String> {
        self.expand_for(template, &SettingsContext::new("", "", "", Platform::MacOs))
    }

    /// Expands macro references in `template`, resolving conditional
    /// assignments against `context`'s `sdk`/`arch`.
    ///
    /// # Errors
    ///
    /// The same typed diagnostics as [`Self::expand`].
    pub fn expand_for(&self, template: &str, context: &SettingsContext) -> ModelResult<String> {
        let expander = Expander {
            stack: self,
            context: Some(context),
        };
        expander.expand_template(template, &mut Vec::new(), None, 0)
    }

    /// Fully expands the value of `var` (conditionals resolved with all
    /// condition parameters absent), or `None` when no layer defines it.
    ///
    /// # Errors
    ///
    /// The same typed diagnostics as [`Self::expand`].
    pub fn resolve(&self, var: &str) -> ModelResult<Option<String>> {
        self.resolve_for(var, &SettingsContext::new("", "", "", Platform::MacOs))
    }

    /// Fully expands the value of `var`, resolving conditional
    /// assignments against `context`'s `sdk`/`arch`.
    ///
    /// # Errors
    ///
    /// The same typed diagnostics as [`Self::expand`].
    pub fn resolve_for(&self, var: &str, context: &SettingsContext) -> ModelResult<Option<String>> {
        let expander = Expander {
            stack: self,
            context: Some(context),
        };
        match expander.lookup_raw(var, None)? {
            None => Ok(None),
            Some((raw, idx)) => {
                let mut chain = vec![var.to_owned()];
                Ok(Some(expander.expand_template(
                    &raw,
                    &mut chain,
                    Some((var, idx)),
                    0,
                )?))
            }
        }
    }
}

/// Composes the canonical settings stack for one IR target (the HM-19
/// composition seam): the [`crate::SettingsCatalog`]'s platform defaults, the
/// hermetic builtins computed from `context`, then the project and
/// target layers from the IR and the caller's CLI layer. Callers with
/// xcconfig-derived values push [`layer_names::PROJECT_XCCONFIG`] /
/// [`layer_names::TARGET_XCCONFIG`] layers themselves (parsing stays
/// with HM-34); the canonical order is [`CANONICAL_LAYERS`].
#[must_use]
pub fn target_settings_stack(
    project: &Project,
    target: &Target,
    context: &SettingsContext,
    cli: &BTreeMap<String, String>,
) -> SettingsStack {
    let catalog = SettingsCatalog::load();
    let mut stack = SettingsStack::new();
    stack.push_layer(
        layer_names::PLATFORM_DEFAULTS,
        catalog.platform_defaults(context.platform),
    );
    stack.push_layer(layer_names::BUILTINS, context.builtin_values());
    stack.push_layer(layer_names::PROJECT, project.settings.clone());
    stack.push_layer(layer_names::TARGET, target.settings.clone());
    stack.push_layer(layer_names::CLI, cli.clone());
    stack
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_layers_override_earlier_ones() {
        let mut stack = SettingsStack::new();
        stack.push_layer(
            "project",
            BTreeMap::from([("V".to_owned(), "project".to_owned())]),
        );
        stack.push_layer("cli", BTreeMap::from([("V".to_owned(), "cli".to_owned())]));
        assert_eq!(stack.lookup("V"), Some("cli"));
    }
}
