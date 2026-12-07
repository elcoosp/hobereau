//! The ordered [`SettingsStack`] and the `$(VAR)` / `$(VAR:identifier)`
//! expansion subset (the v1 HM-07 A2 contract, kept verbatim; the v2
//! plan carries it under A.6/A.11 until the settings milestones rewrite
//! it).

use std::collections::BTreeMap;

use crate::error::{ModelError, ModelResult};

/// One named layer of build settings. Layers are pushed onto a
/// [`SettingsStack`] in ascending precedence — project → target → config →
/// CLI overrides (§5.6).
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

    /// The layer name (`"project"`, `"config"`, …).
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The layer's settings, keyed by setting name.
    #[must_use]
    pub const fn values(&self) -> &BTreeMap<String, String> {
        &self.values
    }
}

/// The ordered build-settings stack (§5.6): layers pushed in ascending
/// precedence; lookup resolves from the highest-pushed layer downwards.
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

    /// The value of `var` from the highest-precedence layer that defines
    /// it, or `None` when no layer defines it.
    #[must_use]
    pub fn lookup(&self, var: &str) -> Option<&str> {
        self.layers
            .iter()
            .rev()
            .find_map(|layer| layer.values.get(var).map(String::as_str))
    }

    /// Expands `$(VAR)` and `$(VAR:identifier)` references in `template`
    /// (HM-07 A2). The subset is flat: one level of expansion, no nested
    /// references, no escape syntax — a `$` not followed by `(` is literal.
    /// The `identifier` modifier maps every character outside
    /// `[A-Za-z0-9_]` to `_`.
    ///
    /// # Errors
    ///
    /// [`ModelError::SettingsExpansion`] (`HBR-0402`) — a typed
    /// diagnostic, never a panic — when the reference names an unknown
    /// variable, when the modifier is unsupported, or when the reference
    /// is unterminated.
    pub fn expand(&self, template: &str) -> ModelResult<String> {
        let mut out = String::with_capacity(template.len());
        let mut chars = template.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch != '$' {
                out.push(ch);
                continue;
            }
            if chars.peek() != Some(&'(') {
                out.push('$');
                continue;
            }
            chars.next();
            let mut reference = String::new();
            let mut closed = false;
            for inner in chars.by_ref() {
                if inner == ')' {
                    closed = true;
                    break;
                }
                reference.push(inner);
            }
            if !closed {
                return Err(ModelError::SettingsExpansion {
                    detail: format!("unterminated reference after '$({reference}'"),
                });
            }
            let (name, modifier) = match reference.split_once(':') {
                Some((name, modifier)) => (name, Some(modifier)),
                None => (reference.as_str(), None),
            };
            let value = self
                .lookup(name)
                .ok_or_else(|| ModelError::SettingsExpansion {
                    detail: format!("unknown variable $({reference})"),
                })?;
            match modifier {
                None => out.push_str(value),
                Some("identifier") => {
                    for ch in value.chars() {
                        if ch.is_ascii_alphanumeric() || ch == '_' {
                            out.push(ch);
                        } else {
                            out.push('_');
                        }
                    }
                }
                Some(modifier) => {
                    return Err(ModelError::SettingsExpansion {
                        detail: format!("unsupported modifier in $({reference}): {modifier:?}"),
                    });
                }
            }
        }
        Ok(out)
    }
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
