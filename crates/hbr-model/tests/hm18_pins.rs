// HM-18 acceptance pins (milestones/HM-18.md), each quoted verbatim in a
// comment above the test that encodes it (ARCHITECTURE testing-tiers
// convention).
//
// HM-18 refactors the v1 §5.6 model (closed seven-product set, single
// platform, `deps: Vec<String>` — docs/archive/ARCHITECTURE-v1.md §12
// HM-07) into the v2 canonical IR: Workspace / Project / Target with
// `platforms`, `headers`, ordered phases and typed `Dependency` kinds, a
// non_exhaustive nine-kind Product set, ImportProvenance with spans, and
// the schema-versioned deterministic dump.

use std::collections::BTreeMap;

use hbr_diag::Code;
use hbr_fixtures::golden_check_str;
use hbr_model::{
    BuildPhase, Dependency, DependencyKind, ImportProvenance, Importer, PhaseKind, Platform,
    Product, Project, Span, Target, Workspace,
};

// HM-18 A1: "Importers lower into the model; downstream crates never see
// importer types (enforced by a dependency-DAG test)."
#[test]
fn a1_dependency_dag_keeps_importer_types_out_of_the_model() {
    let manifest = std::fs::read_to_string(format!("{}/Cargo.toml", env!("CARGO_MANIFEST_DIR")))
        .expect("hbr-model Cargo.toml is readable");
    // The importer crates must not appear anywhere in hbr-model's
    // dependency tables (normal or dev): the model is a leaf of the A.5
    // DAG (hbr-model <- diag, events).
    for importer in ["hbr-pbxproj", "hbr-swiftpm", "hbr-xcconfig", "hbr-import"] {
        assert!(
            !manifest.contains(importer),
            "the model must not depend on importer crate {importer}"
        );
    }
    // The IR's provenance records importer identity as data (an enum of
    // names), never as importer types: the workspace carries spans, not
    // pbxproj objects.
    let provenance = ImportProvenance::new(Importer::Pbxproj)
        .with_source("Hello.xcodeproj/project.pbxproj")
        .with_span("sources", Span::new(1024, 64));
    assert_eq!(provenance.importer_name(), "pbxproj");
    assert_eq!(
        provenance.spans.get("sources"),
        Some(&Span::new(1024, 64)),
        "spans ride the model as plain data"
    );
}

// HM-18 A2: "An unknown product type produces a diagnostic, never a
// silent skip."
#[test]
fn a2_unknown_product_type_produces_a_diagnostic() {
    let error = Product::from_name("SharedLibrary").expect_err("unknown product fails closed");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        Code::new(403),
        "unknown product is HBR-0403"
    );
    assert!(
        !diagnostic.remediation().is_empty(),
        "the diagnostic carries remediation"
    );
    assert!(
        diagnostic.message().contains("SharedLibrary"),
        "the message names the offending type: {:?}",
        diagnostic.message()
    );
    // The v2 product set: non_exhaustive, closed. HM-18 pinned nine
    // kinds; HM-36 (ADR-0017 decision 4) adds the aggregate target as the
    // additive tenth, pinned by HM-36's scope line ("Native, aggregate
    // targets"); HM-44 adds the macro target as the additive eleventh,
    // pinned by HM-44's scope line ("Macro targets planned as
    // host-platform actions").
    assert_eq!(
        Product::ALL.len(),
        11,
        "the v2 product set has eleven kinds"
    );
    assert_eq!(
        Product::from_name("CommandLineTool"),
        Ok(Product::CommandLineTool)
    );
    assert_eq!(Product::from_name("XCFramework"), Ok(Product::XCFramework));
    assert_eq!(Product::from_name("Aggregate"), Ok(Product::Aggregate));
    assert_eq!(Product::from_name("Macro"), Ok(Product::Macro));
}

// HM-18 A3: "The model dump is golden-stable across runs and checkout
// roots."
#[test]
fn a3_model_dump_is_golden_stable_across_runs_and_checkout_roots() {
    let first = demo_workspace().dump_json();
    let second = demo_workspace().dump_json();
    assert_eq!(first, second, "two runs dump identically");
    // No checkout-root data can leak into the dump: the IR carries no
    // absolute paths (A.6) — assert the strongest local case.
    let scratch_root = std::env::temp_dir().display().to_string();
    assert!(
        !first.contains(&scratch_root),
        "the dump carries no absolute paths"
    );
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/model_dump_v1.json");
    golden_check_str(&golden, &first).expect("A3: the dump matches the golden");
    // The dump declares its schema version.
    assert!(
        first.contains("\"schema_version\""),
        "the dump carries schema_version: {first}"
    );
}

// HM-18 A4: "A target dependency cycle is reported with its path."
#[test]
fn a4_dependency_cycle_is_reported_with_its_path() {
    let app = Target::new("App", Product::Application, vec!["main.swift".to_owned()])
        .with_dep(Dependency::target("Lib"))
        .with_dep(Dependency::target("Tool"));
    let lib = Target::new("Lib", Product::StaticLib, vec!["lib.swift".to_owned()])
        .with_dep(Dependency::target("Tool"));
    let tool = Target::new(
        "Tool",
        Product::CommandLineTool,
        vec!["tool.swift".to_owned()],
    )
    .with_dep(Dependency::target("App"));
    let workspace = Workspace::new().with_project(
        Project::new("Cycle")
            .with_target(app)
            .with_target(lib)
            .with_target(tool),
    );
    let error = workspace.validate().expect_err("a cycle fails validation");
    let diagnostic = error.diagnostic();
    assert_eq!(
        diagnostic.code(),
        Code::new(409),
        "dependency cycles are HBR-0409"
    );
    assert!(
        diagnostic.message().contains("App -> Lib -> Tool -> App"),
        "the message carries the cycle path: {:?}",
        diagnostic.message()
    );
}

#[test]
fn validation_reports_duplicate_names_missing_sources_and_unknown_deps() {
    // Duplicate target names within one project (HBR-0410).
    let duplicate = Workspace::new().with_project(
        Project::new("Dup")
            .with_target(Target::new(
                "A",
                Product::Application,
                vec!["a.swift".to_owned()],
            ))
            .with_target(Target::new(
                "A",
                Product::StaticLib,
                vec!["a2.swift".to_owned()],
            )),
    );
    let error = duplicate.validate().expect_err("duplicate names fail");
    assert_eq!(error.diagnostic().code(), Code::new(410));

    // Duplicate project names across the workspace (HBR-0410).
    let duplicate_projects = Workspace::new()
        .with_project(Project::new("Same").with_target(Target::new(
            "A",
            Product::Application,
            vec!["a.swift".to_owned()],
        )))
        .with_project(Project::new("Same").with_target(Target::new(
            "B",
            Product::Application,
            vec!["b.swift".to_owned()],
        )));
    let error = duplicate_projects
        .validate()
        .expect_err("duplicate project names fail");
    assert_eq!(error.diagnostic().code(), Code::new(410));

    // A target with no sources at all (HBR-0411).
    let no_sources = Workspace::new().with_project(Project::new("Empty").with_target(Target::new(
        "A",
        Product::Application,
        Vec::new(),
    )));
    let error = no_sources.validate().expect_err("missing sources fail");
    assert_eq!(error.diagnostic().code(), Code::new(411));

    // A target-kind dependency naming no target of the project (HBR-0412).
    let unknown_dep = Workspace::new().with_project(
        Project::new("Dangling").with_target(
            Target::new("A", Product::Application, vec!["a.swift".to_owned()])
                .with_dep(Dependency::target("Ghost")),
        ),
    );
    let error = unknown_dep.validate().expect_err("unknown deps fail");
    assert_eq!(error.diagnostic().code(), Code::new(412));

    // A healthy workspace validates.
    let healthy = demo_workspace();
    assert!(healthy.validate().is_ok(), "the demo workspace validates");
}

#[test]
fn dependency_kinds_cover_the_v2_set() {
    assert_eq!(Dependency::target("Core").kind, DependencyKind::Target);
    assert_eq!(
        Dependency::from_kind(DependencyKind::Product, "HelloKit").kind,
        DependencyKind::Product
    );
    assert_eq!(
        Dependency::from_kind(DependencyKind::Framework, "SwiftUI").kind,
        DependencyKind::Framework
    );
    assert_eq!(
        Dependency::from_kind(DependencyKind::SdkLib, "libz").kind,
        DependencyKind::SdkLib
    );
    assert_eq!(
        Dependency::from_kind(DependencyKind::Xcframework, "MyKit").kind,
        DependencyKind::Xcframework
    );
    assert_eq!(
        Dependency::from_kind(DependencyKind::Package, "swift-argument-parser").kind,
        DependencyKind::Package
    );
}

#[test]
fn targets_carry_platforms_headers_phases_and_provenance() {
    let provenance =
        ImportProvenance::new(Importer::Manifest).with_span("sources", Span::new(8, 12));
    let target = Target::new(
        "HelloApp",
        Product::Application,
        vec!["main.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_headers(vec!["include/bridge.h".to_owned()])
    .with_phase(BuildPhase::new(
        PhaseKind::Resources,
        vec!["Assets/carrot.txt".to_owned()],
    ))
    .with_dep(Dependency::from_kind(DependencyKind::SdkLib, "libz"))
    .with_provenance(provenance.clone());
    assert_eq!(target.platforms, vec![Platform::MacOs]);
    assert_eq!(target.headers, ["include/bridge.h"]);
    assert_eq!(target.phases.len(), 1, "ordered phases ride the target");
    assert_eq!(target.phases[0].kind, PhaseKind::Resources);
    assert_eq!(
        target.deps[0].kind,
        DependencyKind::SdkLib,
        "deps carry typed kinds"
    );
    assert_eq!(target.provenance, Some(provenance));
    assert!(
        target.provenance.is_some(),
        "provenance travels with the target for diagnostics"
    );
}

/// The golden demo model: one workspace, two projects, targets covering
/// deps with kinds, an ordered resource phase and manifest provenance.
fn demo_workspace() -> Workspace {
    let settings = BTreeMap::from([
        ("SWIFT_VERSION".to_owned(), "6.0".to_owned()),
        ("MACOSX_DEPLOYMENT_TARGET".to_owned(), "13.0".to_owned()),
    ]);
    let provenance = ImportProvenance::new(Importer::Manifest).with_source("hobereau.toml");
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
    .with_provenance(provenance.clone());
    let core = Target::new(
        "HelloCore",
        Product::StaticLib,
        vec!["Sources/HelloCore/Core.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_provenance(provenance.clone());
    let tool = Target::new(
        "hello-cli",
        Product::CommandLineTool,
        vec!["Sources/hello-cli/main.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs])
    .with_provenance(provenance);
    let app_project = Project::new("HelloAppProject")
        .with_settings(settings)
        .with_provenance(ImportProvenance::new(Importer::Manifest))
        .with_target(app)
        .with_target(core)
        .with_target(tool);
    let kit = Target::new(
        "HelloKit",
        Product::XCFramework,
        vec!["Sources/HelloKit/Kit.swift".to_owned()],
    )
    .with_platforms(vec![Platform::MacOs]);
    Workspace::new()
        .with_project(app_project)
        .with_project(Project::new("KitProject").with_target(kit))
}
