//! HM-18 demo: the canonical IR end to end — a Workspace of two projects
//! lowered from importer-shaped data, validated (dependency cycles,
//! duplicate names, missing sources), dumped deterministically, and
//! inspected. No importer types: everything rides the IR types
//! (`Workspace`/`Project`/`Target`/`Dependency`/`ImportProvenance`).
//!
//! Run: `cargo run -p hbr-model --example model_dump`

use std::collections::BTreeMap;

use hbr_model::{
    BuildPhase, Dependency, DependencyKind, ImportProvenance, Importer, PhaseKind, Platform,
    Product, Project, Span, Target, Workspace,
};

fn main() {
    // The importers lower into the model; the model never sees importer
    // types — provenance records where each node came from, with spans.
    let manifest_provenance =
        || ImportProvenance::new(Importer::Manifest).with_source("hobereau.toml");
    let pbxproj_provenance = ImportProvenance::new(Importer::Pbxproj)
        .with_source("Hello.xcodeproj/project.pbxproj")
        .with_span("sources", Span::new(4096, 512));

    let app = Target::new(
        "HelloApp",
        Product::Application,
        vec!["Sources/HelloApp/Hello.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_dep(Dependency::target("HelloCore"))
    .with_dep(Dependency::from_kind(DependencyKind::SdkLib, "libz"))
    .with_phase(BuildPhase::new(
        PhaseKind::Resources,
        vec!["Sources/HelloApp/Assets/carrot.txt".to_owned()],
    ))
    .with_provenance(manifest_provenance());
    let core = Target::new(
        "HelloCore",
        Product::StaticLib,
        vec!["Sources/HelloCore/Core.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_headers(vec!["include/HelloCore/bridge.h".to_owned()])
    .with_provenance(manifest_provenance());
    let imported = Target::new(
        "LegacyTool",
        Product::CommandLineTool,
        vec!["Legacy/LegacyTool/main.m".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_provenance(pbxproj_provenance);

    let settings = BTreeMap::from([
        ("SWIFT_VERSION".to_owned(), "6.0".to_owned()),
        ("MACOSX_DEPLOYMENT_TARGET".to_owned(), "13.0".to_owned()),
    ]);
    let workspace = Workspace::new()
        .with_project(
            Project::new("HelloAppProject")
                .with_settings(settings)
                .with_provenance(manifest_provenance())
                .with_target(app)
                .with_target(core)
                .with_target(imported),
        )
        .with_project(
            Project::new("KitProject").with_target(
                Target::new(
                    "HelloKit",
                    Product::XCFramework,
                    vec!["Sources/HelloKit/Kit.swift".to_owned()],
                )
                .with_platforms(vec![Platform::MacOs]),
            ),
        );

    // Validation: cycles, duplicate names, missing sources, unknown local
    // edges (A4 carries the cycle path).
    match workspace.validate() {
        Ok(()) => println!("workspace validates (no cycles, unique names, sources present)\n"),
        Err(error) => {
            let diagnostic = error.diagnostic();
            println!(
                "validation failed: {} {}\n  remediation: {}\n",
                diagnostic.code(),
                diagnostic.message(),
                diagnostic.remediation()
            );
        }
    }

    // The deterministic, schema-versioned dump (A3): byte-stable across
    // runs and checkout roots.
    println!("{}", workspace.dump_json());
}
