//! The HM-70 demo (`examples/product_specs.rs`): product types as data —
//! the `ProductTypeSpec` registry walk (every kind's record: the pbxproj
//! spelling, the Mach-O binary type, the wrapper shape, the install
//! directory, the required plist keys), the deliberate refusals (kext,
//! dext — the A3 diagnostic naming the type), the loadable-bundle link
//! consult (A2) and the command-line tool's requested `Info.plist`
//! section (A4) — runnable on Linux (pure consults; no tools run).
//!
//! Run: `cargo run -p hbr-bundle --example product_specs`

use std::collections::BTreeMap;

use hbr_bundle::{BundlePlan, cli_info_plist_section, loadable_bundle_link};
use hbr_model::{MachOType, Product, SUPPORTED, Target, UNSUPPORTED, from_product_type};

fn main() {
    println!("== the product-type registry (one record per supported kind) ==");
    for row in SUPPORTED {
        let spelling = row.product_type.unwrap_or("(no pbxproj spelling)");
        let binary = match row.binary_type {
            MachOType::Execute => "MH_EXECUTE",
            MachOType::Dylib => "MH_DYLIB",
            MachOType::Bundle => "MH_BUNDLE",
            MachOType::StaticArchive => "static archive",
            MachOType::None => "(no binary)",
        };
        let wrapper = match (row.package_type, row.extension, row.install_dir) {
            (Some(pkg), Some(ext), dir) => {
                format!("{pkg} .{ext} installs at {}", dir.unwrap_or("(standalone)"))
            }
            _ => "not a wrapper".to_owned(),
        };
        println!(
            "  {:<16} {:<44} {:<14} {} requires {:?}",
            row.product.as_str(),
            spelling,
            binary,
            wrapper,
            row.required_plist_keys
        );
    }

    println!("\n== the consults are the only string path (A1) ==");
    for spelling in [
        "com.apple.product-type.application",
        "com.apple.product-type.tool",
        "com.apple.product-type.xpc-service",
    ] {
        let row = from_product_type(spelling).expect("a registered spelling");
        println!("  {spelling} -> {}", row.product);
    }
    println!("\n== the deliberate refusals name the type (A3) ==");
    for row in UNSUPPORTED {
        let error = from_product_type(row.product_type).expect_err("unsupported");
        println!("  {} -> {}", row.product_type, error.diagnostic().message());
    }

    println!(
        "\n== loadable bundles link with MH_BUNDLE and -bundle_loader when a host is declared (A2) =="
    );
    let hosted = loadable_bundle_link(
        Product::Bundle,
        Some("build/bin/Host.app/Contents/MacOS/Host"),
    )
    .expect("a loadable bundle consults");
    println!(
        "  Bundle + host -> binary type {:?} (filetype {:?}), -bundle_loader {}",
        hosted.binary_type,
        hosted.binary_type.filetype(),
        hosted.bundle_loader.as_deref().unwrap_or("(none)")
    );
    let freestanding = loadable_bundle_link(Product::Bundle, None).expect("consult");
    println!(
        "  Bundle, no host -> binary type {:?}, no -bundle_loader element ({:?})",
        freestanding.binary_type, freestanding.bundle_loader
    );
    let refused = loadable_bundle_link(Product::Application, Some("build/bin/Host"));
    println!(
        "  Application + host -> refused: {}",
        refused
            .expect_err("not a loadable shape")
            .diagnostic()
            .message()
    );

    println!("\n== command-line tools embed an Info.plist section only when requested (A4) ==");
    println!(
        "  unrequested -> {:?}",
        cli_info_plist_section(None).expect("nothing")
    );
    println!(
        "  requested   -> {:?}",
        cli_info_plist_section(Some("build/obj/tool_Info.plist")).expect("the triplet")
    );

    println!("\n== the builder consults the registry (A1) ==");
    for (product, expected) in [
        (Product::Application, "HelloApp.app"),
        (Product::AppExtension, "HelloWidget.appex"),
        (Product::TestBundle, "HelloTests.xctest"),
    ] {
        let plan = plan_for(product);
        println!(
            "  {} -> {} (PkgInfo {})",
            plan.product,
            plan.app_dir_name(),
            plan.pkg_info().trim()
        );
        assert_eq!(plan.app_dir_name(), expected);
    }
}

/// A minimal `Application`-settings target of `product` (the plist
/// synthesis fills the registry's required keys).
fn plan_for(product: Product) -> BundlePlan {
    BundlePlan::for_target(
        &Target {
            name: if product == Product::Application {
                "HelloApp".to_owned()
            } else if product == Product::TestBundle {
                "HelloTests".to_owned()
            } else {
                "HelloWidget".to_owned()
            },
            product,
            platforms: vec![hbr_model::Platform::Ios],
            headers: Vec::new(),
            phases: Vec::new(),
            build_rules: Vec::new(),
            provenance: None,
            min_os: "18.0".to_owned(),
            sources: vec!["Sources/Hello/main.swift".to_owned()],
            resources: Vec::new(),
            deps: Vec::new(),
            settings: BTreeMap::from([(
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            )]),
        },
        "build/obj/Hello.o",
    )
    .expect("the registry describes the kind")
}
