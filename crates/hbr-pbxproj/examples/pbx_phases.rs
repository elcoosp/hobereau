//! HM-37 example (milestones/HM-37.md: "runnable demo of the capability;
//! uses fakes on Linux"): lower the build phases of a realistic
//! `.pbxproj` — sources with per-file compiler flags, headers with
//! public/private attributes, frameworks weak and required, an embed-
//! frameworks copy phase, a shell script phase and a build rule, plus the
//! linker settings — into the ordered canonical phases and print them.
//!
//! The fail-closed paths are demonstrated the way the HM-36 example does
//! it: a script phase refuses execution with `HBR-0419` (nothing trusts
//! a script before the HM-52 trust model), an unmapped `dstSubfolderSpec`
//! refuses with `HBR-0426`, an exotic `OTHER_LDFLAGS` token refuses with
//! `HBR-0427` naming the token, and an unknown phase isa refuses with
//! `HBR-0428`.
//!
//! Run with: `cargo run -p hbr-pbxproj --example pbx_phases`

use hbr_model::PhasePayload;
use hbr_pbxproj::import_project_report;

/// The demo document: one application target whose phases exercise every
/// HM-37 noun, ordered the way Xcode executes them (A1).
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
			buildSettings = {
				SDKROOT = macosx;
				MACOSX_DEPLOYMENT_TARGET = "13.0";
				ARCHS = "$(ARCHS_STANDARD)";
				LD_RUNPATH_SEARCH_PATHS = "@executable_path/../Frameworks @loader_path";
				OTHER_LDFLAGS = "-framework Foundation -weak_framework Sparkle -rpath @loader_path";
			};
		};
		AE0000000000000000000001 = {
			isa = PBXGroup;
			children = ();
			sourceTree = "<group>";
		};
		AF0000000000000000000001 = {
			isa = PBXNativeTarget;
			name = "HelloApp";
			productType = "com.apple.product-type.application";
			buildConfigurationList = AC0000000000000000000001;
			buildPhases = (
				AA00000000000000000000A1, /* sources */
				AA00000000000000000000B1, /* headers */
				AA00000000000000000000C1, /* frameworks */
				AA00000000000000000000D1, /* copy files (embed frameworks) */
				AA00000000000000000000E1, /* shell script */
			);
			buildRules = (
				AA00000000000000000000F1,
			);
		};
		AA00000000000000000000A1 = {
			isa = PBXSourcesBuildPhase;
			files = (
				BA0000000000000000000001, /* flags on this one */
				BA0000000000000000000002,
			);
		};
		BA0000000000000000000001 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000001;
			settings = { COMPILER_FLAGS = "-fno-objc-arc"; };
		};
		BA0000000000000000000002 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000002;
		};
		CA0000000000000000000001 = {
			isa = PBXFileReference;
			path = "src/app/legacy.m";
		};
		CA0000000000000000000002 = {
			isa = PBXFileReference;
			path = "src/app/main.swift";
		};
		AA00000000000000000000B1 = {
			isa = PBXHeadersBuildPhase;
			files = (
				BA0000000000000000000003,
				BA0000000000000000000004,
			);
		};
		BA0000000000000000000003 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000003;
			settings = { ATTRIBUTES = (Public, ); };
		};
		BA0000000000000000000004 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000004;
			settings = { ATTRIBUTES = Private; };
		};
		CA0000000000000000000003 = {
			isa = PBXFileReference;
			path = "include/app/public.h";
		};
		CA0000000000000000000004 = {
			isa = PBXFileReference;
			path = "include/app/private.h";
		};
		AA00000000000000000000C1 = {
			isa = PBXFrameworksBuildPhase;
			files = (
				BA0000000000000000000005,
				BA0000000000000000000006,
			);
		};
		BA0000000000000000000005 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000005;
			settings = { ATTRIBUTES = (Weak, ); };
		};
		BA0000000000000000000006 = {
			isa = PBXBuildFile;
			fileRef = CA0000000000000000000006;
		};
		CA0000000000000000000005 = {
			isa = PBXFileReference;
			path = "Frameworks/Sparkle.framework";
		};
		CA0000000000000000000006 = {
			isa = PBXFileReference;
			path = "Frameworks/AppKit.framework";
		};
		AA00000000000000000000D1 = {
			isa = PBXCopyFilesBuildPhase;
			dstSubfolderSpec = 10;
			dstPath = "";
			files = ();
		};
		AA00000000000000000000E1 = {
			isa = PBXShellScriptBuildPhase;
			name = "SwiftGen";
			shellScript = "swiftgen run\n";
			inputPaths = ( "$(SRCROOT)/Templates/app.stencil", );
			outputPaths = ( "$(DERIVED_SOURCES)/app.swift", );
			files = ();
		};
		AA00000000000000000000F1 = {
			isa = PBXBuildRule;
			compilerSpec = "com.apple.xcode.tools.shell.compiler";
			name = "Generate";
			script = "./tools/gen.sh\n";
			filePatterns = "*.gen";
			inputFiles = ( "src/generated/model.gen", );
			outputFiles = ( "src/generated/model.swift", );
		};
	};
}
"#;

fn main() {
    println!("== build phases lowering (HM-37) ==");
    let (project, report) =
        import_project_report(DOCUMENT, None).expect("the demo document lowers");
    let target = project.target("HelloApp").expect("the target lowers");

    println!(
        "target {} ({}): {} phases, {} build rules, in execution order",
        target.name,
        target.product,
        target.phases.len(),
        target.build_rules.len(),
    );
    for (index, phase) in target.phases.iter().enumerate() {
        print!("  [{index}] {}", phase.kind);
        match &phase.payload {
            PhasePayload::Plain => println!(", {} input(s)", phase.inputs.len()),
            PhasePayload::Files(files) => {
                println!(", {} input(s)", phase.inputs.len());
                for (path, settings) in files {
                    let mut detail = Vec::new();
                    if let Some(flags) = &settings.compiler_flags {
                        detail.push(format!("COMPILER_FLAGS={flags:?}"));
                    }
                    if !settings.attributes.is_empty() {
                        detail.push(format!("ATTRIBUTES={:?}", settings.attributes));
                    }
                    match detail.len() {
                        0 => println!("        {path}: (no per-file settings)"),
                        _ => println!("        {path}: {}", detail.join(", ")),
                    }
                }
            }
            PhasePayload::Copy(destination) => println!(
                ", destination {} + subpath {:?}",
                destination.token, destination.subpath
            ),
            PhasePayload::Script(script) => println!(
                ", script {:?} (trusted: {})",
                script.name.as_deref().unwrap_or("(unnamed)"),
                script.trusted
            ),
        }
    }

    println!("\n== typed linker flags (the report channel) ==");
    let flags = report
        .link_flags
        .get("HelloApp")
        .expect("the demo target carries linker settings");
    println!("  archs: {:?}", flags.archs);
    println!("  runpaths: {:?}", flags.runpath_search_paths);
    for flag in &flags.ldflags {
        println!("  ldflag: {}", flag.render());
    }

    println!("\n== the fail-closed gates ==");
    // A2: the lowered script record refuses to execute until HM-52's
    // trust model clears it.
    let PhasePayload::Script(script) = &target.phases[4].payload else {
        panic!("the fifth phase is the shell script");
    };
    match script.ensure_execution_allowed() {
        Ok(()) => unreachable!("nothing trusts a script yet"),
        Err(error) => {
            let diagnostic = error.diagnostic();
            println!(
                "  script gate: {} [{}]: {}\n    remediation: {}",
                diagnostic.code(),
                diagnostic.severity(),
                diagnostic.message(),
                diagnostic.remediation()
            );
        }
    }

    // A3: a token outside the mapped set refuses the import, naming the
    // token; A4's unknown dstSubfolderSpec and the exotic phase isa
    // refuse the same way.
    for (label, document) in [
        (
            "linker flag refusal (HBR-0427)",
            DOCUMENT.replace(
                "-framework Foundation -weak_framework Sparkle -rpath @loader_path",
                "-sectcreate __TEXT __text",
            ),
        ),
        (
            "copy destination refusal (HBR-0426)",
            DOCUMENT.replace("dstSubfolderSpec = 10;", "dstSubfolderSpec = 99;"),
        ),
        (
            "unsupported phase refusal (HBR-0428)",
            DOCUMENT.replace("isa = PBXCopyFilesBuildPhase;", "isa = PBXWeirdBuildPhase;"),
        ),
    ] {
        match import_project_report(&document, None) {
            Ok(_) => panic!("{label} must refuse"),
            Err(error) => {
                let diagnostic = error.diagnostic();
                println!(
                    "  {label}: {}: {}\n    remediation: {}",
                    diagnostic.code(),
                    diagnostic.message(),
                    diagnostic.remediation()
                );
            }
        }
    }
}
