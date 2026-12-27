//! HM-36 example (milestones/HM-36.md: "runnable demo of the capability;
//! uses fakes on Linux"): lower a realistic `.pbxproj` — an Xcode 16-era
//! document with a synchronized folder, a group-resolved file reference,
//! an aggregate target, a cross-project container proxy and a remote
//! Swift package — into the canonical model and print the report.
//!
//! The document is lowered twice: once without a project root (the pure
//! text path; the synchronized group then fails closed with `HBR-0424`,
//! demonstrating the honest refusal) and once with a real temporary
//! project root, where the folder enumerates sorted and the exceptions
//! carve the listed files out of the target's membership.

use std::fs;

use hbr_pbxproj::{import_project, import_project_report, import_project_str};

/// The demo document: `objectVersion = 77` (the Xcode 16+ generation),
/// one synchronized source folder, one exception set, a local dependency,
/// a cross-project proxy dependency and a remote package product.
const DOCUMENT: &str = r#"// !$*UTF8*$!
{
	archiveVersion = "1";
	objectVersion = "77";
	classes = ();
	objects = {
		AB0000000000000000000001 = {
			isa = PBXProject;
			name = "Demo";
			mainGroup = AE0000000000000000000001;
			buildConfigurationList = AC0000000000000000000001;
		};
		AC0000000000000000000001 = {
			isa = XCConfigurationList;
			buildConfigurations = (AD0000000000000000000001,);
		};
		AD0000000000000000000001 = {
			isa = XCBuildConfiguration;
			name = Debug;
			baseConfigurationReference = FD0000000000000000000001;
			buildSettings = {
				SDKROOT = macosx;
				GCC_PREPROCESSOR_DEFINITIONS = (
					"DEMO=1",
					"EXTRA=2",
				);
			};
		};
		FD0000000000000000000001 = {
			isa = PBXFileReference;
			lastKnownFileType = text.xcconfig;
			path = Generated.xcconfig;
			sourceTree = SOURCE_ROOT;
		};
		AE0000000000000000000001 = {
			isa = PBXGroup;
			children = (
				EA0000000000000000000001,
			);
			sourceTree = "<group>";
		};
		EA0000000000000000000001 = {
			isa = PBXFileSystemSynchronizedRootGroup;
			path = Sources;
			exceptions = (
				EB0000000000000000000001,
			);
			sourceTree = "";
		};
		EB0000000000000000000001 = {
			isa = PBXFileSystemSynchronizedBuildFileExceptionSet;
			membershipExceptions = (
				"Info.plist",
			);
			target = AF0000000000000000000001;
		};
		AF0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "DemoApp";
			productType = "com.apple.product-type.application";
			fileSystemSynchronizedGroups = (EA0000000000000000000001,);
			dependencies = (
				DE0000000000000000000001,
				DE0000000000000000000002,
			);
			packageProductDependencies = (CE0000000000000000000001,);
		};
		BA0000000000000000000001 = {
			isa = PBXAggregateTarget;
			name = "Everything";
			dependencies = (
				DE0000000000000000000003,
			);
		};
		DE0000000000000000000001 = {
			isa = PBXTargetDependency;
			target = CF0000000000000000000001;
		};
		DE0000000000000000000002 = {
			isa = PBXTargetDependency;
			targetProxy = CA0000000000000000000001;
		};
		DE0000000000000000000003 = {
			isa = PBXTargetDependency;
			target = AF0000000000000000000001;
		};
		CA0000000000000000000001 = {
			isa = PBXContainerItemProxy;
			containerPortal = FC0000000000000000000001;
			proxyType = 1;
			remoteGlobalIDString = DE00000000000000000000AD;
			remoteInfo = OtherLib;
		};
		FC0000000000000000000001 = {
			isa = PBXFileReference;
			path = Other.xcodeproj;
			sourceTree = SOURCE_ROOT;
		};
		CF0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "DemoCore";
			productType = "com.apple.product-type.library.static";
			dependencies = ();
		};
		CB0000000000000000000001 = {
			isa = XCRemoteSwiftPackageReference;
			repositoryURL = "https://example.com/ExampleKit";
			requirement = {
				kind = upToNextMajorVersion;
				minimumVersion = "1.2.0";
			};
		};
		CE0000000000000000000001 = {
			isa = XCSwiftPackageProductDependency;
			package = CB0000000000000000000001;
			productName = ExampleKit;
		};
	};
}
"#;

fn main() {
    // The pure-text path: the synchronized group is disk-backed, so the
    // lowering refuses with HBR-0424 instead of guessing.
    match import_project_str(DOCUMENT) {
        Err(error) => {
            let diagnostic = error.diagnostic();
            println!(
                "text-only lowering: {} {}",
                diagnostic.code(),
                diagnostic
                    .context()
                    .get("detail")
                    .cloned()
                    .unwrap_or_default()
            );
        }
        Ok(_) => println!("text-only lowering: unexpectedly succeeded"),
    }

    // The real path: a temporary project root with the on-disk folder the
    // synchronized group names. The enumeration is sorted and the
    // exception set carves Info.plist out of DemoApp's membership.
    let root = std::env::temp_dir().join(format!("hbr-pbxproj-pbx-lower-{}", std::process::id()));
    let sources = root.join("Sources/Sub");
    fs::create_dir_all(&sources).expect("create the demo project tree");
    for file in [
        "Sources/main.swift",
        "Sources/util.swift",
        "Sources/Info.plist",
    ] {
        fs::write(root.join(file), "// demo\n").expect("write demo file");
    }
    fs::write(sources.join("inner.swift"), "// demo\n").expect("write nested demo file");

    let (project, report) =
        import_project_report(DOCUMENT, Some(&root)).expect("the demo document lowers");
    println!("project {}:", project.name);
    for target in &project.targets {
        println!("  target {} ({})", target.name, target.product.as_str());
        for source in &target.sources {
            println!("    source  {source}");
        }
        for resource in &target.resources {
            println!("    resource {resource}");
        }
        for dep in &target.deps {
            println!("    dep     {dep}");
        }
    }
    println!("project settings: {:?}", project.settings);
    if report.unknown_isas.is_empty() {
        println!("unknown isa kinds: (none)");
    } else {
        println!(
            "unknown isa kinds: {}",
            report
                .unknown_isas
                .iter()
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    for package in &report.packages {
        match package {
            hbr_pbxproj::PackageRef::Remote { url, requirement } => {
                println!("package remote {url} ({})", requirement.render());
            }
            hbr_pbxproj::PackageRef::Local { path } => {
                println!("package local {path}");
            }
        }
    }

    // Determinism: a second import over the same tree produces identical
    // targets.
    let again = import_project(DOCUMENT, &root).expect("second demo lowering");
    assert_eq!(
        project.targets, again.targets,
        "the lowering is deterministic"
    );

    let _ = fs::remove_dir_all(&root);
}
