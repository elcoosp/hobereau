//! The lowering into [`hbr_model::SettingsStack`] layers (HM-34 scope:
//! "lowering into `SettingsStack` layers").
//!
//! Design (pinned to the Swift Build assignment model,
//! `Sources/SWBMacro/MacroValueAssignmentTable.swift`, commit
//! `74f596481b6ee6de2e0c836a8b59d23b5c9a7dfe`): an xcconfig table keeps a
//! per-macro *chain* of assignments — the last assignment wins, and
//! `$(inherited)` resolves to the *next* assignment in that chain
//! (`nextInheritedValue`), which is how the classic accumulation idiom
//! (`KEY = a` then `KEY = $(inherited) b` → `a b`) and the include-chain
//! accumulation work. The [`hbr_model::SettingsStack`] equivalent of a
//! chain node is a layer below the referencing one, so the lowering
//! pushes **one layer per assignment**, replaying [`Document::order`] (the
//! exact push order): the last assignment becomes the top layer, and
//! `$(inherited)` resolves through the layers below — reaching past the
//! whole xcconfig chain into the caller's own layers, exactly the Swift
//! Build parent-scope semantics (ADR-0016 decision 2).
//!
//! Conditional assignments lower as bracket keys
//! (`KEY[arch=arm64]`), the form [`hbr_model::SettingsLayer`] documents;
//! they resolve at evaluation time (a matching condition wins within a
//! layer, a non-matching one does not shadow lower layers). Because each
//! assignment gets its own layer, file order governs plain-vs-conditional
//! precedence across assignments — matching the Swift Build chain, where
//! `firstMatchingCondition` walks the chain in push order and an
//! unconditional assignment stops the walk.
//!
//! Condition *parameters* the model does not know (its [`hbr_model`]
//! settings layer validates `sdk`/`arch`) are kept verbatim here and fail
//! closed with `HBR-0415` at evaluation — the model's typed diagnostic,
//! never a silent skip.

use std::collections::BTreeMap;

use hbr_model::SettingsStack;

use crate::ast::{Document, Entry};

/// Lowers `document` onto `stack`, pushing one layer named `layer_name`
/// per assignment in the Swift Build push order. Callers name the layer
/// after the canonical slot the file feeds —
/// [`hbr_model::layer_names::PROJECT_XCCONFIG`] or
/// [`hbr_model::layer_names::TARGET_XCCONFIG`] — so the composition in
/// `hbr_model::settings::target_settings_stack` reads the layers as its
/// own.
pub fn lower_into(document: &Document, stack: &mut SettingsStack, layer_name: &str) {
    for reference in &document.order {
        let Some(parsed) = document.files.get(&reference.file) else {
            // Unreachable by construction: every order reference names a
            // file the document holds.
            continue;
        };
        let Some(Entry::Assignment {
            key,
            conditions,
            value,
            ..
        }) = parsed.entries.get(reference.entry)
        else {
            continue;
        };
        let mut map_key = key.clone();
        for condition in conditions {
            map_key.push_str(&condition.to_bracket());
        }
        stack.push_layer(layer_name, BTreeMap::from([(map_key, value.clone())]));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use hbr_model::{Platform, SettingsContext, SettingsStack};

    use super::*;
    use crate::ast::ParsedFile;
    use crate::parser::parse_str;

    #[test]
    fn conditional_keys_lower_as_bracket_keys() {
        let parsed: ParsedFile = parse_str("A[arch=arm64] = 1\nB = 2\n", "t.xcconfig");
        let document = Document::single(parsed);
        let mut stack = SettingsStack::new();
        lower_into(&document, &mut stack, "target-xcconfig");
        assert_eq!(stack.layers().len(), 2);
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs)
            .with_sdk("macosx")
            .with_arch("arm64");
        assert_eq!(
            stack
                .resolve_for("A", &context)
                .expect("expands")
                .as_deref(),
            Some("1")
        );
        assert_eq!(
            stack
                .resolve_for("B", &context)
                .expect("expands")
                .as_deref(),
            Some("2")
        );
    }

    #[test]
    fn each_assignment_is_its_own_layer_in_push_order() {
        let parsed = parse_str("A = first\nA = second\n", "t.xcconfig");
        let document = Document::single(parsed);
        let mut stack = SettingsStack::new();
        lower_into(&document, &mut stack, "target-xcconfig");
        assert_eq!(stack.layers().len(), 2, "one layer per assignment");
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        assert_eq!(
            stack
                .resolve_for("A", &context)
                .expect("expands")
                .as_deref(),
            Some("second"),
            "the last assignment is the top layer"
        );
    }

    #[test]
    fn inherited_reaches_layers_the_caller_pushed_below() {
        let parsed = parse_str("A = $(inherited) -own\n", "t.xcconfig");
        let document = Document::single(parsed);
        let mut stack = SettingsStack::new();
        stack.push_layer(
            "project",
            BTreeMap::from([("A".to_owned(), "-base".to_owned())]),
        );
        lower_into(&document, &mut stack, "project-xcconfig");
        let context = SettingsContext::new("P", "T", "Debug", Platform::MacOs);
        assert_eq!(
            stack
                .resolve_for("A", &context)
                .expect("expands")
                .as_deref(),
            Some("-base -own")
        );
    }

    #[test]
    fn empty_documents_lower_to_nothing() {
        let document = Document::default();
        let mut stack = SettingsStack::new();
        let before = stack.layers().len();
        lower_into(&document, &mut stack, "project-xcconfig");
        assert_eq!(
            stack.layers().len(),
            before,
            "the empty document adds no layer"
        );
    }
}
