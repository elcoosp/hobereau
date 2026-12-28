//! Runnable demo of the iina availability-xcconfig expansion
//! (`SWIFT_ACTIVE_COMPILATION_CONDITIONS = $AVAILABLE_$(SDK_VERSION_MAJOR)`):
//! the deprecated unbracketed `$AVAILABLE_` macro name absorbs the
//! adjacent `$(SDK_VERSION_MAJOR)` subexpression, and the probed SDK
//! version supplies the `SDK_VERSION*` builtins. An unknown reference
//! fails closed with the typed `HBR-0402` diagnostic.
//!
//! Run with `cargo run -p hbr-model --example sdk_availability`.

use std::collections::BTreeMap;

use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};

fn main() {
    let project = Project::new("iina");
    let mut target = Target::new("iina", Product::Application, vec!["main.swift".to_owned()]);
    target.settings = BTreeMap::from([
        (
            "AVAILABLE_120000".to_owned(),
            "OS_X_10_12_AVAILABLE MACOS_12_AVAILABLE".to_owned(),
        ),
        (
            "AVAILABLE_130000".to_owned(),
            "$(AVAILABLE_120000) MACOS_13_AVAILABLE".to_owned(),
        ),
        (
            "SWIFT_ACTIVE_COMPILATION_CONDITIONS".to_owned(),
            "$AVAILABLE_$(SDK_VERSION_MAJOR)".to_owned(),
        ),
    ]);
    let context = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_sdk_version("13.0");
    let stack = target_settings_stack(&project, &target, &context, &BTreeMap::new());
    let conditions = stack
        .resolve_for("SWIFT_ACTIVE_COMPILATION_CONDITIONS", &context)
        .expect("the availability chain expands")
        .expect("the setting is defined");
    println!("SDK_VERSION_MAJOR = 130000");
    println!("SWIFT_ACTIVE_COMPILATION_CONDITIONS = {conditions}");

    let unknown = stack
        .expand_for("$AVAILABLE_$(SDK_VERSION_MAJOR)", &context)
        .is_ok();
    println!("the availability reference resolves: {unknown}");
    let no_sdk = SettingsContext::new("iina", "iina", "Debug", Platform::MacOs);
    let stack = target_settings_stack(&project, &target, &no_sdk, &BTreeMap::new());
    match stack.resolve_for("SWIFT_ACTIVE_COMPILATION_CONDITIONS", &no_sdk) {
        Ok(value) => println!("unexpected expansion without an SDK: {value:?}"),
        Err(error) => println!("without an SDK version: {}", error.diagnostic().message()),
    }
}
