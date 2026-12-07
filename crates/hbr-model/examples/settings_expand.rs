//! HM-19 demo: the layered build settings end to end — the canonical
//! [`target_settings_stack`] composition over IR project/target layers,
//! hermetic builtins, conditional settings resolved by specificity, the
//! documented modifiers and `$(inherited)` — all evaluated on Linux with
//! no Apple tooling (T2 discipline: fakes only).
//!
//! Run: `cargo run -p hbr-model --example settings_expand`

use std::collections::BTreeMap;

use hbr_model::{Platform, Product, Project, SettingsContext, Target, target_settings_stack};

fn main() {
    // The IR nodes carry their own settings layers (HM-18 fields); HM-19
    // composes them with the platform defaults and the builtins.
    let project = Project::new("HelloApp").with_settings(BTreeMap::from([
        ("PRODUCT_NAME".to_owned(), "HelloApp".to_owned()),
        (
            "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
            "dev.example.$(PRODUCT_NAME:rfc1034identifier)".to_owned(),
        ),
        ("OTHER_LDFLAGS".to_owned(), "-framework AppKit".to_owned()),
    ]));
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["Sources/HelloApp/Hello.swift".to_owned()],
    )
    .with_settings(BTreeMap::from([
        // $(inherited) pulls the project layer's flags down; the target
        // layer extends them.
        ("OTHER_LDFLAGS".to_owned(), "$(inherited) -lobjc".to_owned()),
        // Conditional assignment: macOS device builds only.
        (
            "OTHER_LDFLAGS[sdk=macosx][arch=arm64]".to_owned(),
            "$(inherited) -lPeregrineSupport".to_owned(),
        ),
        (
            "PRODUCT_MODULE_NAME".to_owned(),
            "$(PRODUCT_NAME:c99extidentifier)".to_owned(),
        ),
    ]));
    let cli = BTreeMap::from([("SWIFT_VERSION".to_owned(), "6.0".to_owned())]);
    let context = SettingsContext::new(
        project.name.clone(),
        target.name.clone(),
        "Debug",
        Platform::MacOs,
    )
    .with_sdk("macosx")
    .with_arch("arm64");

    let stack = target_settings_stack(&project, &target, &context, &cli);
    let names: Vec<&str> = stack
        .layers()
        .iter()
        .map(hbr_model::SettingsLayer::name)
        .collect();
    println!("layers (ascending precedence): {names:?}");

    let resolved: BTreeMap<String, String> = [
        "PRODUCT_NAME",
        "PRODUCT_MODULE_NAME",
        "PRODUCT_BUNDLE_IDENTIFIER",
        "OTHER_LDFLAGS",
        "SWIFT_VERSION",
        "MACOSX_DEPLOYMENT_TARGET",
        "SRCROOT",
        "BUILT_PRODUCTS_DIR",
        "CONFIGURATION_BUILD_DIR",
        "OBJROOT",
        "TEMP_DIR",
        "DERIVED_FILE_DIR",
    ]
    .into_iter()
    .filter_map(|var| {
        stack
            .resolve_for(var, &context)
            .expect("every demo setting resolves")
            .map(|value| (var.to_owned(), value))
    })
    .collect();

    println!("\nresolved settings (conditional + modifiers + builtins):");
    for (name, value) in &resolved {
        println!("  {name} = {value:?}");
    }

    // A4: no key-relevant builtin value carries an absolute checkout
    // path — everything lives under the workspace-relative
    // .hobereau/build tree.
    for name in [
        "BUILT_PRODUCTS_DIR",
        "OBJROOT",
        "TEMP_DIR",
        "DERIVED_FILE_DIR",
    ] {
        let value = resolved.get(name).expect("builtin directories resolve");
        assert!(
            value.starts_with(".hobereau/"),
            "{name}={value} must stay under .hobereau/"
        );
    }
    println!(
        "\nbuiltin directories are hermetic under .hobereau/build \
         ({} layers composed in canonical order)",
        stack.layers().len(),
    );
}
