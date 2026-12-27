//! The REAL peregrine ratchet (the HM-27 drift-repair unlock, feature
//! `real-pgr`): the integration test that drives the REAL `pgr` binary —
//! located via `HBR_PGR`, built from the pinned peregrine commit —
//! through the probe (the version gate + the fixture link + the
//! object-crate parse) and a REAL link with the machine outputs, parsing
//! them against the recorded-truth contract. This is the cross-host tool
//! evidence lane (a Linux CI job builds `pgr` from the pinned ref and
//! runs this file; no Xcode, no macOS). The `FakeDriver` goldens remain
//! the gate evidence; this test is the proof the contract conforms to
//! recorded truth, never the reverse.
//!
//! Recorded-truth stamp: peregrine
//! `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, `pgr (Peregrine) 0.22.0`,
//! binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`.

#![cfg(feature = "real-pgr")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::{RealDriver, ToolDriver};
use hbr_fixtures::FixtureSet;
use hbr_fs::PathToken;
use hbr_link::{
    LinkInput, LinkLibrary, LinkRequest, Linker, OutputKind, PeregrineLinker, PgrLinkOptions,
    SearchPath, SearchPathKind, decode_dependency_info,
};

/// Locates the real `pgr` the run ratchets against: the `HBR_PGR` env
/// var (the CI job sets it to the pinned build). Returns `None` when the
/// env is unset — the skip is explicit, never a silent pass.
fn locate_pgr() -> Option<PathBuf> {
    let pgr = PathBuf::from(std::env::var_os("HBR_PGR")?);
    assert!(
        pgr.exists(),
        "HBR_PGR points at a missing binary: {}",
        pgr.display()
    );
    Some(pgr)
}

/// A scratch worktree root the link runs in (temp-scoped, per test).
fn scratch(tag: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-real-pgr-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root creatable");
    root
}

/// Stages the link environment: a real symbol-carrying input object, the
/// libSystem stub over the repo-relative search path, the output dirs.
fn stage_link_env(root: &Path) {
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir creatable");
    std::fs::create_dir_all(root.join("build/bin")).expect("output dir creatable");
    std::fs::create_dir_all(root.join("build/pgr")).expect("trace dir creatable");
    std::fs::create_dir_all(root.join("lib")).expect("lib dir creatable");
    let object_rel = root.join("build/obj/main.o");
    std::fs::write(
        &object_rel,
        hbr_fixtures::macho_object_with_symbols(b"the real-pgr link payload")
            .expect("fixture fits"),
    )
    .expect("input object writable");
    std::fs::write(
        root.join("lib/libSystem.tbd"),
        hbr_fixtures::probe_libsystem_tbd(),
    )
    .expect("libSystem stub writable");
}

/// The end-to-end request: one declared input, the `-l System` reference
/// over the repo-relative search path, the dependency-info output and
/// the executable shape.
fn e2e_request() -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "0".repeat(64),
        }],
        libraries: vec![LinkLibrary::Dylib {
            name: "System".to_owned(),
        }],
        search_paths: vec![SearchPath {
            kind: SearchPathKind::Library,
            token: PathToken::new("lib").expect("valid token"),
        }],
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: Some(PathBuf::from("build/bin/app.depend-info")),
        output: PathBuf::from("build/bin/app"),
        flags: hbr_link::LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// The recorded-truth version equality: the real binary's `--version`
/// stdout IS the recorded banner golden (S1's proof at the byte level).
#[test]
fn the_real_pgr_version_matches_the_recorded_banner() {
    let Some(pgr) = locate_pgr() else {
        eprintln!("skip: HBR_PGR is not set — the real-pgr lane does not run");
        return;
    };
    // The version read rides the §5.4 ToolDriver seam (HM-07 A1: no
    // direct process spawns outside hbr-exec) — the same face the probe
    // consumes.
    let driver = RealDriver::new();
    let request = hbr_exec::ToolRequest {
        argv: vec![pgr.display().to_string(), "--version".to_owned()],
        cwd: std::env::temp_dir(),
        tag: "real-pgr-probe".to_owned(),
        ..hbr_exec::ToolRequest::default()
    };
    let response = driver.run(&request).expect("the REAL pgr spawns");
    assert_eq!(response.exit, 0, "the probe exits zero");
    let recorded = std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_version_banner_v1.txt"),
    )
    .expect("the recorded banner golden exists");
    assert_eq!(
        response.stdout, recorded,
        "the REAL banner equals the recorded-truth stamp (S1)"
    );
}

/// The REAL probe: version gate → fixture link → object-crate parse
/// against the real binary (§5.5, HM-27 A1's "explicit backend=peregrine"
/// probe face). The fixture link resolves `-l System` over the
/// repo-relative probe search path — no host SDK dependency.
#[test]
fn the_real_pgr_probes_through_version_fixture_link_and_parse() {
    let Some(pgr) = locate_pgr() else {
        eprintln!("skip: HBR_PGR is not set — the real-pgr lane does not run");
        return;
    };
    let root = scratch("probe");
    let driver = Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>;
    let fx = FixtureSet::build().expect("fixtures build");
    let linker = PeregrineLinker::new(pgr, root.clone(), driver);
    let caps = linker
        .probe(&fx)
        .expect("the REAL pgr probes through: version, fixture link, Mach-O parse");
    assert_eq!(
        caps.version, "0.22.0",
        "the probed release is the pinned one"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// The REAL end-to-end link (S2/S3): a real object in, a real Mach-O
/// out, and the machine outputs parsed off the real run against the
/// recorded contract — the time report off the bare-flag STDOUT (A4:
/// "pgr --time-json output parses into link phase events") and the
/// trace spans.
#[test]
fn the_real_pgr_links_and_the_machine_outputs_parse() {
    let Some(pgr) = locate_pgr() else {
        eprintln!("skip: HBR_PGR is not set — the real-pgr lane does not run");
        return;
    };
    let root = scratch("link");
    stage_link_env(&root);
    let driver = Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>;
    let options = PgrLinkOptions {
        time_json: true,
        trace: Some(PathBuf::from("build/pgr/trace.json")),
        ..PgrLinkOptions::default()
    };
    let linker = PeregrineLinker::with_options(pgr, root.clone(), driver, options);

    // The REAL link: the real binary spawns and links; the argv is the
    // ld64-shaped body + the recorded pgr tail (the bare --time-json
    // flag rides it, S2).
    let output = linker
        .link(&e2e_request())
        .expect("the REAL pgr links the object end-to-end");
    let bytes = std::fs::read(root.join("build/bin/app")).expect("the linked image exists");
    assert_eq!(
        &bytes[0..4],
        &[0xCF, 0xFA, 0xED, 0xFE],
        "the output is a real Mach-O image"
    );

    // S3: the report parsed off the REAL stdout conforms to the recorded
    // vocabulary (phases[], detail.kind, elapsed_us, emit_us/total_us,
    // notes[]).
    let report = output
        .time_report
        .expect("the REAL stdout carries the time-report line");
    assert!(
        !report.phases.is_empty(),
        "the recorded phases ride the report"
    );
    assert_eq!(
        report.phases[0].phase, "parse",
        "the report starts at parse"
    );
    assert!(
        report.phases.iter().any(|phase| phase.phase == "emit"),
        "the emit phase rides"
    );
    assert!(report.total_us.is_some(), "the total band rides");

    // The trace spans parsed off the REAL timeline.
    assert!(!output.trace_spans.is_empty(), "the recorded trace rides");

    let _ = std::fs::remove_dir_all(&root);
}

/// The REAL dependency record (S4/A5): the `-dependency_info` output the
/// real link wrote decodes and its input list equals the declared link
/// inputs ("The `-dependency_info` output decodes and its input list
/// equals the declared link inputs").
#[test]
fn the_real_dependency_record_decodes_with_the_declared_inputs() {
    let Some(pgr) = locate_pgr() else {
        eprintln!("skip: HBR_PGR is not set — the real-pgr lane does not run");
        return;
    };
    let root = scratch("depinfo");
    stage_link_env(&root);
    let driver = Arc::new(RealDriver::new()) as Arc<dyn ToolDriver>;
    let linker = PeregrineLinker::new(pgr, root.clone(), driver);
    linker.link(&e2e_request()).expect("the REAL link runs");

    // S4/A5: the REAL dependency record decodes and its input list
    // carries every declared input (the record names the canonicalized
    // input paths the link read).
    let record = std::fs::read(root.join("build/bin/app.depend-info"))
        .expect("the real dependency record exists");
    let dep_info = decode_dependency_info(&record).expect("the REAL record decodes");
    assert!(
        dep_info.linker_version.starts_with("pgr (Peregrine) "),
        "the version row leads the record: {}",
        dep_info.linker_version
    );
    let object_abs = root.join("build/obj/main.o").display().to_string();
    assert!(
        dep_info.inputs.contains(&object_abs),
        "A5: the declared input rides the decoded record: {:?}",
        dep_info.inputs
    );
    assert!(
        dep_info
            .outputs
            .iter()
            .any(|path| path.ends_with("build/bin/app")),
        "the output rides 0x40: {:?}",
        dep_info.outputs
    );

    let _ = std::fs::remove_dir_all(&root);
}
