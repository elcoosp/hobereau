//! HM-70 pins (`milestones/HM-70.md`), the bundle half: the product-type
//! registry consults the bundle stage reads — the wrapper shape (package
//! signature, extension, install dir, required plist keys) and the link
//! consults for loadable bundles (A2) and command-line tools (A4). The
//! registry itself lives in `hbr-model`
//! (`crates/hbr-model/src/product_type.rs`); these tests prove the
//! builder consumes it instead of branching, and that the consults'
//! elements ride the real link seam (`crates/hbr-link/tests/hm70_pins.rs`
//! carries the argv half).

use hbr_bundle::{
    BundleError, BundlePlan, InfoPlist, LoadableBundleLink, REQUIRED_INFO_PLIST_KEYS,
    cli_info_plist_section, loadable_bundle_link,
};
use hbr_model::{MachOType, Platform, Product, Target, UNIVERSAL_BUNDLE_PLIST_KEYS, spec};

use std::collections::BTreeMap;

/// A minimal canonical target of `product` with the identity settings
/// the plist synthesis needs.
fn target(product: Product) -> Target {
    Target {
        name: "Demo".to_owned(),
        product,
        platforms: vec![Platform::MacOs],
        min_os: "13.0".to_owned(),
        sources: vec!["src/main.swift".to_owned()],
        resources: Vec::new(),
        headers: Vec::new(),
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.demo".to_owned(),
            ),
            ("CURRENT_PROJECT_VERSION".to_owned(), "1".to_owned()),
            ("MARKETING_VERSION".to_owned(), "1.0.0".to_owned()),
        ]),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
    }
}

// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A1: "Each supported product type is described by a ProductTypeSpec
//   record and no importer or builder branches on raw product-type
//   strings." (the builder half; the registry half lives in `hbr-model`'s
//   pins and the importer half in `hbr-pbxproj`'s)
/// The builder consults the registry for every product-shaped column:
/// the wrapper extension (`app_dir_name`), the package signature
/// (`pkg_info`) and the embed install directory (`executable_tokens`)
/// all come from the record — the same shapes the branch table produced,
/// now read from data.
#[test]
fn a1_the_builder_consults_the_registry_for_the_wrapper_shape() {
    let shapes = [
        (Product::Application, "Demo.app", "APPL"),
        (Product::Framework, "Demo.framework", "FMWK"),
        (Product::Bundle, "Demo.bundle", "BNDL"),
        (Product::AppExtension, "Demo.appex", "XPC!"),
        (Product::TestBundle, "Demo.xctest", "BNDL"),
    ];
    for (product, dir_name, signature) in shapes {
        let plan = BundlePlan::for_target(&target(product), "build/obj/Demo.o")
            .expect("the registry describes the kind");
        assert_eq!(plan.app_dir_name(), dir_name, "{product} extension column");
        assert_eq!(
            plan.pkg_info(),
            format!("{signature}????\n"),
            "{product} package column"
        );
    }
    // Non-bundle products refuse at construction exactly as before —
    // the registry has no package signature for them (HBR-0804).
    let error = BundlePlan::for_target(&target(Product::StaticLib), "build/obj/libDemo.a")
        .expect_err("a static archive assembles no bundle");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0804");
}

// A1 (the required-keys consult): the wrapped products' required set is
// the registry column, parity-checked against the HM-29 universal const.
/// Every wrapped product's registry column equals
/// `REQUIRED_INFO_PLIST_KEYS` — the registry is the consult, the const
/// stays the pinned universal set, and the parity check keeps them
/// locked.
#[test]
fn a1_the_required_keys_column_is_parity_checked_against_the_universal_set() {
    for product in [
        Product::Application,
        Product::Framework,
        Product::Bundle,
        Product::AppExtension,
        Product::TestBundle,
    ] {
        assert_eq!(
            spec(product).expect("row").required_plist_keys,
            REQUIRED_INFO_PLIST_KEYS,
            "{product} requires the universal bundle keys"
        );
    }
    assert_eq!(UNIVERSAL_BUNDLE_PLIST_KEYS, REQUIRED_INFO_PLIST_KEYS);
}

// A1 (the validation consult): the plan validator checks the registry
// column, not a hard-coded set.
/// A plan missing a registry-required key fails with `HBR-0802` — the
/// consult feeds the validator (the behavior the HM-29 A2 pin recorded).
#[test]
fn a1_the_validator_checks_the_registry_required_keys() {
    let mut plan =
        BundlePlan::for_target(&target(Product::Application), "build/obj/Demo.o").expect("plan");
    let mut entries = (*plan.info_plist.entries()).clone();
    entries.remove("CFBundleShortVersionString");
    plan.info_plist = InfoPlist::from_entries(entries);
    let error = plan
        .validate()
        .expect_err("missing a registry-required key");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0802");
    let complete =
        BundlePlan::for_target(&target(Product::Application), "build/obj/Demo.o").expect("plan");
    complete
        .validate()
        .expect("the synthesized plist fills the registry set");
}

// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A2: "Loadable bundles link with MH_BUNDLE and -bundle_loader when a
//   host is declared." (the consult half; the argv half lives in
//   `hbr-link`'s pins)
/// The loadable-bundle consult returns the registry's `MH_BUNDLE` binary
/// type and the declared host; with no host declared it returns the
/// binary type alone, and a non-loadable product refuses with the
/// not-a-bundle diagnostic.
#[test]
fn a2_the_loadable_bundle_consult_carries_the_binary_type_and_the_host() {
    let with_host = loadable_bundle_link(
        Product::Bundle,
        Some("build/bin/Host.app/Contents/MacOS/Host"),
    )
    .expect("a loadable bundle consults");
    assert_eq!(with_host.binary_type, MachOType::Bundle, "MH_BUNDLE");
    assert_eq!(
        with_host.bundle_loader.as_deref(),
        Some("build/bin/Host.app/Contents/MacOS/Host"),
        "the declared host rides the consult"
    );
    let without_host = loadable_bundle_link(Product::Bundle, None).expect("consult");
    assert_eq!(
        without_host,
        LoadableBundleLink {
            binary_type: MachOType::Bundle,
            bundle_loader: None,
        }
    );
    // Test bundles load the same way (the xctest runner is the host).
    let xctest = loadable_bundle_link(Product::TestBundle, Some("build/bin/xctest"))
        .expect("a test bundle is a loadable bundle");
    assert_eq!(xctest.binary_type, MachOType::Bundle);
    let error = loadable_bundle_link(Product::Application, Some("build/bin/Host"))
        .expect_err("an application is not a loadable bundle");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0804");
    let error = loadable_bundle_link(Product::Bundle, Some("/abs/Host"))
        .expect_err("an absolute host path is not a repo-relative token");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0801");
}

// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A4: "Command-line tools embed an Info.plist section only when
//   requested." (the consult half; the argv half lives in `hbr-link`'s
//   pins)
/// The command-line tool consult returns nothing when no plist is
/// requested, and the canonical `-sectcreate __TEXT __info_plist <path>`
/// triplet when one is; a non-token path refuses typed.
#[test]
fn a4_the_cli_plist_section_is_returned_only_when_requested() {
    assert_eq!(
        cli_info_plist_section(None).expect("unrequested is empty"),
        Vec::<String>::new(),
        "no request, no section"
    );
    assert_eq!(
        cli_info_plist_section(Some("build/obj/tool_Info.plist")).expect("requested"),
        [
            "-sectcreate".to_owned(),
            "__TEXT".to_owned(),
            "__info_plist".to_owned(),
            "build/obj/tool_Info.plist".to_owned()
        ]
    );
    let error = cli_info_plist_section(Some("/abs/tool_Info.plist")).expect_err("absolute path");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0801");
}

#[test]
fn the_error_enum_stays_mapped() {
    let errors: [BundleError; 3] = [
        BundleError::PlanInvalid {
            detail: "consult refusal".to_owned(),
        },
        BundleError::ProductNotBundle {
            product: "StaticLib".to_owned(),
        },
        BundleError::MissingInfoPlistKeys {
            keys: vec!["CFBundleName".to_owned()],
        },
    ];
    for error in errors {
        assert_ne!(error.diagnostic().remediation(), "");
    }
}
