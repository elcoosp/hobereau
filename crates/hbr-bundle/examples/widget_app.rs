//! The HM-68 demo (`examples/widget_app.rs`): an iOS app embedding a
//! `WidgetKit` widget extension — the `.appex` product shape, the
//! `PlugIns/` install path, the `NSExtension` plist keys from the
//! extension-point catalog, the bundle-identifier prefix rule and the
//! application-extension-safe link policy — runnable on Linux (no real
//! tools; bundle assembly is pure file orchestration).
//!
//! Run: `cargo run -p hbr-bundle --example widget_app`

use std::collections::BTreeMap;

use hbr_bundle::{
    BundlePlan, assemble, extension_link_policy, extension_point, nsextension_entries,
};
use hbr_fs::FileCopy;
use hbr_model::{Destination, Environment, Platform, Product, Target};

/// Stages a fake linked Mach-O at `build/bin/<name>`.
fn stage_executable(root: &std::path::Path, name: &str) {
    std::fs::create_dir_all(root.join("build/bin")).expect("bin dir");
    std::fs::write(root.join("build/bin").join(name), b"linked Mach-O").expect("exe written");
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-widget-app-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("root");

    // The host app and the widget extension share the device destination
    // and the identifier prefix (dev.elcoosp.hello → dev.elcoosp.hello.widget).
    let host_target = Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([(
            "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
            "dev.elcoosp.hello".to_owned(),
        )]),
    };
    let widget_target = Target {
        name: "HelloWidget".to_owned(),
        product: Product::AppExtension,
        platforms: vec![Platform::Ios],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "18.0".to_owned(),
        sources: vec!["Sources/HelloWidget/widget.swift".to_owned()],
        resources: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([(
            "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
            "dev.elcoosp.hello.widget".to_owned(),
        )]),
    };

    stage_executable(&root, "HelloApp");
    stage_executable(&root, "HelloWidget");

    let device = Destination::new(Platform::Ios, Environment::Device).expect("admitted");

    // The extension plan: the catalog consult synthesizes the NSExtension
    // dict; the link policy names the safe flag and the kind's entry
    // point (the graph builder rides it into the link request).
    let point = extension_point("com.apple.widgetkit-extension").expect("catalog row");
    let policy = extension_link_policy(point);
    let extension =
        BundlePlan::for_destination(&widget_target, device, "build/bin/HelloWidget", &root, None)
            .expect("the extension plan lowers")
            .with_extension_point("com.apple.widgetkit-extension")
            .expect("the widget point is in the catalog");

    // The host plan embeds the extension; the prefix rule validates the
    // identifier pair at plan time.
    let host = BundlePlan::for_destination(&host_target, device, "build/bin/HelloApp", &root, None)
        .expect("the host plan lowers")
        .with_extension(extension)
        .expect("the prefixed extension embeds");

    let output = assemble(&host, &root, &FileCopy::default()).expect("assembles");
    println!("host: {}", output.app_dir.display());
    println!(
        "extension link policy: flags={:?} entry_point={}",
        policy.flags, policy.entry_point
    );
    let entries = nsextension_entries(point);
    let point_identifier = match entries.get("NSExtension") {
        Some(hbr_bundle::PlistEntry::Dictionary(dict)) => dict
            .get("NSExtensionPointIdentifier")
            .map(|value| match value {
                hbr_bundle::PlistEntry::String(identifier) => identifier.clone(),
                _ => "?".to_owned(),
            }),
        _ => None,
    };
    println!("NSExtension dict: NSExtensionPointIdentifier={point_identifier:?}");

    // The assembled tree: the appex under PlugIns with its canonical
    // plist (the XPC! package type and the NSExtension keys).
    for token in [
        "PlugIns/HelloWidget.appex/Info.plist",
        "PlugIns/HelloWidget.appex/PkgInfo",
    ] {
        let path = output.app_dir.join(token);
        let text = std::fs::read_to_string(&path).expect("appex file");
        let head = text
            .lines()
            .take(if token.ends_with("plist") { 20 } else { 1 });
        println!("--- {token}");
        for line in head {
            println!("{line}");
        }
    }
    let digest = output.digest;
    println!("bundle digest: {digest:.16}…");
}
