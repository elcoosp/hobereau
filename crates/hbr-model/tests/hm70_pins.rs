//! HM-70 pins (`milestones/HM-70.md`): every acceptance pin quoted
//! verbatim in a comment above the test that encodes it. T1/T2 — the
//! product-type registry is pure data (ADR-0008), so every pin is
//! runnable on Linux.

use hbr_model::{
    MachOType, Product, ProductTypeSpec, SUPPORTED, UNSUPPORTED, from_product_type, spec,
};

// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A1: "Each supported product type is described by a ProductTypeSpec
//   record and no importer or builder branches on raw product-type
//   strings."
/// Every kind of the closed `Product` set carries exactly one registry
/// row; every row's pbxproj spelling — and the verified `xpc-service`
/// alias — resolves back to its row through the ONE consult
/// (`from_product_type`), the path importers and builders take instead
/// of branching on raw strings. The non-pbxproj kinds (aggregate, macro,
/// `XCFramework`) carry no spelling column and stay reachable only through
/// their canonical names.
#[test]
fn a1_every_supported_product_type_has_a_spec_record() {
    for product in Product::ALL {
        let row = spec(product).unwrap_or_else(|| panic!("{product} has no registry row"));
        assert_eq!(row.product, product, "the row describes its kind");
    }
    assert_eq!(
        Product::ALL.len(),
        SUPPORTED.len(),
        "one row per kind, no extras"
    );
    for row in SUPPORTED {
        if let Some(spelling) = row.product_type {
            assert_eq!(
                from_product_type(spelling).map(|found| found.product),
                Ok(row.product),
                "the spelling {spelling} round-trips"
            );
        }
    }
    assert_eq!(
        from_product_type("com.apple.product-type.xpc-service").map(|found| found.product),
        Ok(Product::Bundle),
        "the verified XPC-service alias lowers into the loadable-bundle record (the \
         HM-68 embed policy installs services through the XPCServices slot)"
    );
    // The registry is the only string path: an unregistered spelling
    // fails closed with the unknown-product diagnostic (HBR-0403).
    let error = from_product_type("com.apple.product-type.widget-extension")
        .expect_err("unregistered spelling");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0403");
}

// Plan pin (milestones/HM-70.md, Acceptance pins):
// - A3: "Unsupported product types (dext, kext) fail with a typed
//   diagnostic naming the type."
/// The unsupported table recognizes the kernel-extension and `DriverKit`
/// spellings and refuses them with `HBR-3204`, the message naming the
/// Apple type (`kext` / `dext`) — never reading like a typo'd unknown.
#[test]
fn a3_unsupported_types_fail_with_a_typed_diagnostic_naming_the_type() {
    for row in UNSUPPORTED {
        let error = from_product_type(row.product_type).expect_err("unsupported type");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-3204");
        let diagnostic = error.diagnostic();
        let message = diagnostic.message().to_owned();
        assert!(
            message.contains(row.name),
            "the refusal names the type ({}): {message}",
            row.name
        );
        assert!(
            message.contains(row.product_type),
            "the refusal carries the spelling: {message}"
        );
        assert_ne!(diagnostic.remediation(), "");
    }
}

/// The binary-type column: the Mach-O image every kind's binary links
/// as — applications and command-line tools execute, frameworks and
/// standalone dylibs are `MH_DYLIB`, the loadable shapes are
/// `MH_BUNDLE`, the static archive is not a Mach-O image and the
/// aggregate/XCFramework wrappers carry no binary.
#[test]
fn the_binary_type_column_matches_the_product_shapes() {
    let expect = |product: Product| spec(product).expect("row").binary_type;
    assert_eq!(expect(Product::Application), MachOType::Execute);
    assert_eq!(expect(Product::CommandLineTool), MachOType::Execute);
    assert_eq!(
        expect(Product::Macro),
        MachOType::Execute,
        "a host plugin executable"
    );
    assert_eq!(expect(Product::Framework), MachOType::Dylib);
    assert_eq!(expect(Product::DynamicLib), MachOType::Dylib);
    assert_eq!(expect(Product::Bundle), MachOType::Bundle);
    assert_eq!(expect(Product::TestBundle), MachOType::Bundle);
    assert_eq!(expect(Product::AppExtension), MachOType::Bundle);
    assert_eq!(expect(Product::StaticLib), MachOType::StaticArchive);
    assert_eq!(expect(Product::Aggregate), MachOType::None);
    assert_eq!(expect(Product::XCFramework), MachOType::None);
}

/// The mach-o/loader.h filetype constants the column exposes.
#[test]
fn the_macho_filetype_constants_are_the_loader_header_values() {
    assert_eq!(MachOType::Execute.filetype(), Some(0x2), "MH_EXECUTE");
    assert_eq!(MachOType::Dylib.filetype(), Some(0x6), "MH_DYLIB");
    assert_eq!(MachOType::Bundle.filetype(), Some(0x8), "MH_BUNDLE");
    assert_eq!(MachOType::StaticArchive.filetype(), None);
    assert_eq!(MachOType::None.filetype(), None);
}

/// The bundle-shape column: package signature, wrapper extension and
/// embed install directory per kind — the data the bundle stage consults
/// instead of branching (`HM-70` scope: bundle layout, install dir).
#[test]
fn the_bundle_shape_column_carries_package_type_extension_and_install_dir() {
    let row = |product: Product| spec(product).expect("row");
    let appl = row(Product::Application);
    assert_eq!(appl.package_type, Some("APPL"));
    assert_eq!(appl.extension, Some("app"));
    assert_eq!(
        appl.install_dir, None,
        "applications host, they do not embed"
    );
    let framework = row(Product::Framework);
    assert_eq!(framework.package_type, Some("FMWK"));
    assert_eq!(framework.extension, Some("framework"));
    assert_eq!(framework.install_dir, Some("Frameworks"));
    let bundle = row(Product::Bundle);
    assert_eq!(bundle.package_type, Some("BNDL"));
    assert_eq!(bundle.extension, Some("bundle"));
    assert_eq!(bundle.install_dir, Some("PlugIns"));
    let appex = row(Product::AppExtension);
    assert_eq!(
        appex.package_type,
        Some("XPC!"),
        "the HM-68 .appex signature"
    );
    assert_eq!(appex.extension, Some("appex"));
    assert_eq!(appex.install_dir, Some("PlugIns"));
    let xctest = row(Product::TestBundle);
    assert_eq!(xctest.package_type, Some("BNDL"));
    assert_eq!(xctest.extension, Some("xctest"));
    assert_eq!(xctest.install_dir, Some("PlugIns"));
    for product in [
        Product::StaticLib,
        Product::DynamicLib,
        Product::CommandLineTool,
    ] {
        let row = row(product);
        assert_eq!(row.package_type, None, "{product} is no bundle");
        assert_eq!(row.extension, None);
        assert_eq!(row.install_dir, None);
    }
    let xcfw = row(Product::XCFramework);
    assert_eq!(
        xcfw.package_type,
        Some("XFWK"),
        "the HM-69 wrapper signature"
    );
    assert_eq!(xcfw.extension, Some("xcframework"));
    assert_eq!(xcfw.install_dir, None, "distributed, never embedded");
    for product in [Product::Aggregate, Product::Macro] {
        assert_eq!(
            row(product).package_type,
            None,
            "{product} carries no wrapper"
        );
    }
}

/// The required-plist-keys column: wrapped products require the
/// universal six, the `XCFramework` wrapper requires `AvailableLibraries`
/// (the HM-69 golden) and loose products require none.
#[test]
fn the_required_plist_keys_column_matches_the_bundle_stage() {
    let universal = [
        "CFBundleExecutable",
        "CFBundleIdentifier",
        "CFBundleName",
        "CFBundlePackageType",
        "CFBundleShortVersionString",
        "CFBundleVersion",
    ];
    for product in [
        Product::Application,
        Product::Framework,
        Product::Bundle,
        Product::AppExtension,
        Product::TestBundle,
    ] {
        assert_eq!(
            spec(product).expect("row").required_plist_keys,
            universal,
            "{product} requires the universal bundle keys"
        );
    }
    assert_eq!(
        spec(Product::XCFramework).expect("row").required_plist_keys,
        ["AvailableLibraries"],
        "the HM-69 wrapper's own required key"
    );
    for product in Product::ALL {
        if !matches!(
            product,
            Product::Application
                | Product::Framework
                | Product::Bundle
                | Product::AppExtension
                | Product::TestBundle
                | Product::XCFramework
        ) {
            assert!(
                spec(product).expect("row").required_plist_keys.is_empty(),
                "{product} is a loose product: no plist requirement"
            );
        }
    }
}

/// The spelling column covers exactly the pbxproj kinds hobereau lowers
/// — the seven recorded ones, plus the `tool` spelling for command-line
/// tools (the real Xcode constant) — and the non-pbxproj kinds carry
/// `None` rather than a guessed string.
#[test]
fn the_spelling_column_covers_the_pbxproj_kinds_and_refuses_guessed_ones() {
    let spellings = |product: Product| spec(product).expect("row").product_type;
    assert_eq!(
        spellings(Product::Application),
        Some("com.apple.product-type.application")
    );
    assert_eq!(
        spellings(Product::Framework),
        Some("com.apple.product-type.framework")
    );
    assert_eq!(
        spellings(Product::StaticLib),
        Some("com.apple.product-type.library.static")
    );
    assert_eq!(
        spellings(Product::DynamicLib),
        Some("com.apple.product-type.library.dynamic")
    );
    assert_eq!(
        spellings(Product::Bundle),
        Some("com.apple.product-type.bundle")
    );
    assert_eq!(
        spellings(Product::AppExtension),
        Some("com.apple.product-type.app-extension")
    );
    assert_eq!(
        spellings(Product::TestBundle),
        Some("com.apple.product-type.bundle.unit-test")
    );
    assert_eq!(
        spellings(Product::CommandLineTool),
        Some("com.apple.product-type.tool")
    );
    for product in [Product::Aggregate, Product::Macro, Product::XCFramework] {
        assert_eq!(
            spellings(product),
            None,
            "{product} has no pbxproj native-target spelling on record"
        );
    }
}

/// The registry is a `Copy` record set (pure data): the public struct
/// exposes the columns the scope names.
#[test]
fn the_spec_record_is_copyable_and_column_complete() {
    fn assert_columns(spec: &ProductTypeSpec) {
        let _ = (
            spec.product,
            spec.product_type,
            spec.binary_type,
            spec.bundled,
            spec.package_type,
            spec.extension,
            spec.install_dir,
            spec.link_flags,
            spec.required_plist_keys,
        );
    }
    assert_columns(spec(Product::Application).expect("row"));
}

/// The product-default link-flag column starts empty for every kind:
/// the output-kind flag (`-bundle`, `-dylib`) and the request-scoped
/// policies (`-bundle_loader`, `-sectcreate`) are request data
/// (HM-70 A2/A4), not registry rows — the column widens append-only
/// when a kind carries a fixed flag.
#[test]
fn the_link_flag_column_starts_empty_for_every_kind() {
    for row in SUPPORTED {
        assert!(
            row.link_flags.is_empty(),
            "{} carries product-default flags: {:?}",
            row.product,
            row.link_flags
        );
    }
}
