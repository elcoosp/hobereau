//! HM-118 fuzz target: the canonical build-settings expansion (HM-19 /
//! HM-55 bundle settings path).
//!
//! Real public seam: `hbr_model::SettingsStack` — the project layer's
//! `INFOPLIST_FILE`, `PRODUCT_BUNDLE_IDENTIFIER` and related bundle
//! settings carry the fuzz input as raw templates, and `expand` /
//! `resolve` exercise the macro expansion, modifiers, conditional keys
//! and cycle/depth guards. Every malformed template returns the typed
//! `ModelError` — an outcome, never a crash.

#![no_main]

use std::collections::BTreeMap;

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let Ok(text) = std::str::from_utf8(data) else {
        return;
    };
    let mut stack = hbr_model::SettingsStack::new();
    stack.push_layer(
        "project",
        BTreeMap::from([
            ("INFOPLIST_FILE".to_owned(), text.to_owned()),
            ("PRODUCT_BUNDLE_IDENTIFIER".to_owned(), text.to_owned()),
            ("PRODUCT_NAME".to_owned(), text.to_owned()),
            ("TARGETED_DEVICE_FAMILY".to_owned(), text.to_owned()),
            ("KEY".to_owned(), text.to_owned()),
        ]),
    );
    let _ = hbr_model::SettingsStack::expand(&stack, text);
    let _ = hbr_model::SettingsStack::resolve(&stack, "INFOPLIST_FILE");
    let _ = hbr_model::SettingsStack::resolve(&stack, "PRODUCT_BUNDLE_IDENTIFIER");
    let _ = hbr_model::SettingsStack::resolve(&stack, "KEY");
});
