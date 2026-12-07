//! HM-07 demo (docs/ARCHITECTURE.md §12): the `OpenStep` parser and the
//! `hbr-model` importer, plus the `$(VAR)` settings expansion subset.
//!
//! Run with: `cargo run -p hbr-pbxproj --example pbxproj_dump`

use hbr_model::SettingsStack;
use hbr_pbxproj::{import_targets, parse_document};

/// A small deterministic `.pbxproj` document: one application target with a
/// sources phase, a resources phase, a local dependency and per-config
/// build settings — the shape the importer lowers.
const DOC: &str = r#"// !$*UTF8*$!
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
		};
		AA00000000000000000000S1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				AA00000000000000000000BF,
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
		AA00000000000000000000RB = {
			isa = PBXBuildFile;
			fileRef = AA00000000000000000000F2;
		};
		AA00000000000000000000F1 = {
			isa = PBXFileReference;
			path = "src/app/main.swift";
		};
		AA00000000000000000000F2 = {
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
	};
}
"#;

fn main() {
    // The parser alone: comments, nested dicts/arrays, quoted strings and
    // data blobs lower to a golden-stable AST JSON (HM-07 A1).
    let ast = parse_document(DOC).expect("document parses");
    let rendered = serde_json::to_string_pretty(&ast).expect("AST serializes");
    println!(
        "AST JSON (excerpt): {} bytes, root is a dictionary",
        rendered.len()
    );

    // The importer lowers native targets into the canonical model (§5.6);
    // unknown product types would fail closed with HBR-0408 (A3).
    let targets = import_targets(DOC).expect("targets lower");
    for target in &targets {
        println!(
            "\ntarget {} ({}, {}, min macOS {})",
            target.name,
            target.product,
            target
                .primary_platform()
                .map_or("?".to_owned(), |platform| platform.to_string()),
            target.min_os
        );
        println!("  sources:   {:?}", target.sources);
        println!("  resources: {:?}", target.resources);
        println!("  deps:      {:?}", target.deps);
        println!("  settings:  {:?}", target.settings);
    }

    // The settings stack (§5.6) expands $(VAR) and $(VAR:identifier);
    // unsupported modifiers fail closed with HBR-0402 (A2).
    let mut stack = SettingsStack::new();
    stack.push_layer(
        "project",
        [
            ("PRODUCT_NAME", "HelloApp"),
            ("BUNDLE_ID", "dev.example.hello app"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect(),
    );
    let expanded = stack
        .expand("$(PRODUCT_NAME)-$(BUNDLE_ID:identifier)")
        .expect("expansion succeeds");
    println!("\nexpanded: {expanded}");
}
