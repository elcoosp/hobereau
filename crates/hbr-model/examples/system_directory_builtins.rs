//! Runnable demo of the xcodebuild system-directory builtins (HM-55 iina):
//! `FRAMEWORK_SEARCH_PATHS = $(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks`
//! expands through the probed `SYSTEM_LIBRARY_DIR = /System/Library`
//! builtin, and the sibling OS-directory rows seed the same builtin layer.
//!
//! Run with `cargo run -p hbr-model --example system_directory_builtins`.

use std::collections::BTreeMap;

use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};

fn main() {
    let project = Project::new("iina");
    let mut target = Target::new("iina", Product::Application, vec!["main.swift".to_owned()]);
    target.settings = BTreeMap::from([(
        "FRAMEWORK_SEARCH_PATHS".to_owned(),
        "$(inherited) $(SYSTEM_LIBRARY_DIR)/PrivateFrameworks".to_owned(),
    )]);
    let context = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_sdk_version("26.4");
    let stack = target_settings_stack(&project, &target, &context, &BTreeMap::new());
    for key in [
        "FRAMEWORK_SEARCH_PATHS",
        "PROJECT_DIR",
        "SYSTEM_LIBRARY_DIR",
    ] {
        let value = stack
            .resolve_for(key, &context)
            .expect("the builtin expands")
            .expect("the setting is defined");
        println!("{key} = {}", value.trim());
    }
}
