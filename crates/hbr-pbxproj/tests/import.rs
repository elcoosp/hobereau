//! HM-07 importer contract tests (`OpenStep` → `hbr-model` lowering).
//!
//! Plan pin (docs/ARCHITECTURE.md §12, HM-07 A3): "Unknown product types
//! produce a diagnostic, never a silent skip."

use hbr_model::{Dependency, Platform, Product};
use hbr_pbxproj::{PlistValue, import_targets, parse_document};

/// Two native targets (application + static library) with sources, a
/// resources phase, a local dependency and per-config build settings.
const APP_DOC: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "56";
	classes = ();
	objects = {
		AA0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "HelloApp";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AA00000000000000000000CL;
			buildPhases = (
				AA00000000000000000000S1,
				AA00000000000000000000R1,
			);
			dependencies = (
				AA00000000000000000000D1,
			);
		};
		BB0000000000000000000002 = {
			isa = PBXNativeTarget;
			name = "HelloCore";
			productType = "com.apple.product-type.library.static";
			buildConfigurationList = BB00000000000000000000CL;
			buildPhases = (
				BB00000000000000000000S1,
			);
			dependencies = ();
		};
		AA00000000000000000000S1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				AA00000000000000000000BF,
				AA00000000000000000000B2,
			);
		};
		AA00000000000000000000R1 = {
			isa = PBXResourcesBuildPhase;
			files = (
				AA00000000000000000000RB,
			);
		};
		AA00000000000000000000BF = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F1;
		};
		AA00000000000000000000B2 = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F2;
		};
		AA00000000000000000000RB = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F3;
		};
		AA00000000000000000000F1 = {
			isa = PBXFileReference;
			path = "src/app/main.swift";
		};
		AA00000000000000000000F2 = {
			isa = PBXFileReference;
			path = "src/app/util.swift";
		};
		AA00000000000000000000F3 = {
			isa = PBXFileReference;
			path = "src/app/Assets/logo.png";
		};
		AA00000000000000000000D1 = {
			isa = PBXTargetDependency;
			target = BB0000000000000000000002;
		};
		AA00000000000000000000CL = {
			isa = XCConfigurationList;
			buildConfigurations = (
				AA00000000000000000000C1,
				AA00000000000000000000C2,
			);
		};
		AA00000000000000000000C1 = {
			isa = XCBuildConfiguration;
			name = Debug;
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.0";
				PRODUCT_NAME = "HelloApp";
				SWIFT_VERSION = 5.9;
			};
		};
		AA00000000000000000000C2 = {
			isa = XCBuildConfiguration;
			name = Release;
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.1";
				PRODUCT_NAME = "HelloAppPro";
			};
		};
		BB00000000000000000000CL = {
			isa = XCConfigurationList;
			buildConfigurations = (
				BB00000000000000000000C1,
			);
		};
		BB00000000000000000000C1 = {
			isa = XCBuildConfiguration;
			name = Debug;
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.0";
			};
		};
		BB00000000000000000000S1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				BB00000000000000000000BF,
			);
		};
		BB00000000000000000000BF = {
			isa = PBXBuildFile;
			fileRef = BB00000000000000000000F1;
		};
		BB00000000000000000000F1 = {
			isa = PBXFileReference;
			path = "src/core/lib.swift";
		};
	};
}
"#;

#[test]
fn lowers_two_native_targets_into_the_canonical_model() {
    let targets = import_targets(APP_DOC).expect("app document lowers");
    assert_eq!(
        targets.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(),
        vec!["HelloApp", "HelloCore"],
        "targets are returned sorted by name"
    );

    let app = &targets[0];
    assert_eq!(app.product, Product::Application);
    assert_eq!(app.platforms, vec![Platform::MacOs]);
    assert_eq!(
        app.min_os, "13.1",
        "the highest-named config wins the merge"
    );
    assert_eq!(
        app.sources,
        vec![
            "src/app/main.swift".to_owned(),
            "src/app/util.swift".to_owned()
        ],
        "sources follow the build-phase file order"
    );
    assert_eq!(app.resources, vec!["src/app/Assets/logo.png".to_owned()]);
    assert_eq!(
        app.deps,
        vec![Dependency::target("HelloCore")],
        "target-kind edges lower with typed kinds"
    );
    assert_eq!(
        app.settings.get("PRODUCT_NAME").map(String::as_str),
        Some("HelloAppPro"),
        "later-named configs override earlier ones"
    );
    assert_eq!(
        app.settings.get("SWIFT_VERSION").map(String::as_str),
        Some("5.9"),
        "settings present only in one config survive the merge"
    );
    assert_eq!(
        app.settings.get("SDKROOT").map(String::as_str),
        Some("macosx")
    );

    let core = &targets[1];
    assert_eq!(core.product, Product::StaticLib);
    assert_eq!(core.sources, vec!["src/core/lib.swift".to_owned()]);
    assert!(
        core.resources.is_empty(),
        "no resources phase → no resources"
    );
    assert_eq!(core.deps, Vec::<Dependency>::new());
    assert_eq!(core.min_os, "13.0");
}

#[test]
fn a3_unknown_product_type_fails_closed_with_hbr_0408() {
    let doc = r#"{ objects = { AA0000000000000000000001 = {
        isa = PBXNativeTarget;
        name = "XpcThing";
        productType = "com.apple.product-type.watchkit2-extension";
    }; }; }"#;
    // The sample spelling moved (the session-54 genuine-unknown
    // precedent): HM-70 registered the xpc-service alias as a Bundle
    // lowering, so the unregistered `watchkit2-extension` spelling
    // carries the pin.
    let error = import_targets(doc).expect_err("unknown product type never silently skips");
    let diag = error.diagnostic();
    assert_eq!(diag.code().to_string(), "HBR-0408", "registered code");
    assert!(
        diag.message()
            .contains("com.apple.product-type.watchkit2-extension"),
        "the offending productType is quoted: {diag:?}"
    );
    assert!(
        diag.remediation().contains("fail closed"),
        "remediation explains the fail-closed policy: {diag:?}"
    );
}

#[test]
fn a3_missing_product_type_is_also_a_failure() {
    let doc = r#"{ objects = { AA0000000000000000000001 = {
        isa = PBXNativeTarget;
        name = "NoProductType";
    }; }; }"#;
    let error = import_targets(doc).expect_err("missing productType fails closed");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0408");
}

#[test]
fn documents_without_objects_or_native_targets_are_rejected_or_empty() {
    let error = import_targets(r#"{ archiveVersion = "1"; }"#).expect_err("no objects dict");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0406");

    let empty = import_targets(r"{ objects = {}; }").expect("no native targets → no model targets");
    assert!(
        empty.is_empty(),
        "an objects dict without targets lowers to an empty list"
    );
}

#[test]
fn broken_references_and_names_fail_with_hbr_0407() {
    // A target without a name.
    let doc = r#"{ objects = { AA0000000000000000000001 = {
        isa = PBXNativeTarget;
        productType = "com.apple.product-type.application";
    }; }; }"#;
    let error = import_targets(doc).expect_err("nameless target");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");

    // A build file without a fileRef.
    let doc = r#"{ objects = {
        AA0000000000000000000001 = {
            isa = PBXNativeTarget;
            name = "App";
            productType = "com.apple.product-type.application";
            buildPhases = (AA00000000000000000000S1,);
        };
        AA00000000000000000000S1 = {
            isa = PBXSourcesBuildPhase;
            files = (AA00000000000000000000BF,);
        };
        AA00000000000000000000BF = { isa = PBXBuildFile; };
    }; }"#;
    let error = import_targets(doc).expect_err("build file without fileRef");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");

    // A dependency referencing an id that is not a native target.
    let doc = r#"{ objects = {
        AA0000000000000000000001 = {
            isa = PBXNativeTarget;
            name = "App";
            productType = "com.apple.product-type.application";
            dependencies = (AA00000000000000000000D1,);
        };
        AA00000000000000000000D1 = {
            isa = PBXTargetDependency;
            target = AA00000000000000000000XX;
        };
    }; }"#;
    let error = import_targets(doc).expect_err("dangling dependency");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
}

#[test]
fn unknown_sdkroot_fails_with_the_platform_code() {
    let doc = r#"{ objects = {
        AA0000000000000000000001 = {
            isa = PBXNativeTarget;
            name = "IosThing";
            productType = "com.apple.product-type.application";
            buildConfigurationList = AA00000000000000000000CL;
        };
        AA00000000000000000000CL = {
            isa = XCConfigurationList;
            buildConfigurations = (AA00000000000000000000C1,);
        };
        AA00000000000000000000C1 = {
            isa = XCBuildConfiguration;
            name = Debug;
            buildSettings = { SDKROOT = iphoneos; };
        };
    }; }"#;
    let error = import_targets(doc).expect_err("non-macOS SDKROOT is out of scope in phase 1");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0404");
}

#[test]
fn non_string_build_settings_fail_closed() {
    let doc = r#"{ objects = {
        AA0000000000000000000001 = {
            isa = PBXNativeTarget;
            name = "App";
            productType = "com.apple.product-type.application";
            buildConfigurationList = AA00000000000000000000CL;
        };
        AA00000000000000000000CL = {
            isa = XCConfigurationList;
            buildConfigurations = (AA00000000000000000000C1,);
        };
        AA00000000000000000000C1 = {
            isa = XCBuildConfiguration;
            name = Debug;
            buildSettings = { OTHER = ((a), b); };
        };
    }; }"#;
    let error = import_targets(doc).expect_err("array-valued build setting");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0407");
}

#[test]
fn the_parsed_ast_is_available_independently_of_the_import() {
    // The parser is usable on its own (golden tests pin it); importing is a
    // layer above it.
    let value = parse_document(APP_DOC).expect("AST parse");
    let PlistValue::Dict(root) = value else {
        panic!("root dict");
    };
    let Some(PlistValue::Dict(objects)) = root.get("objects") else {
        panic!("objects dict");
    };
    assert_eq!(
        objects.len(),
        19,
        "every object of the fixture is in the AST"
    );
}
