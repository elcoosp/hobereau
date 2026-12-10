//! HM-27 demo (milestones/HM-27.md): the peregrine `pgr` subprocess
//! end-to-end over the §5.5 backend policy — the full
//! [`PgrLinkOptions`] surface (the `-cache` lane under
//! `<cache>/pgr-cache`, the `-verify` gate, `--time-json`/`--trace`
//! parsed into `link_phase`/`link_trace_span` events, the
//! `-dependency_info` record decoded against the declared inputs), the
//! `peregrine.lock` pin, the double-link verify (`byte_identity =
//! Some(true)`), the `auto` fallback with its explicit reason event, and
//! the fail-closed refusals (forced peregrine on a red probe, pin drift,
//! an upstream gap). Zero real tools: the §5.4 driver is scripted.
//!
//! Run with: `cargo run -p hbr-link --example link_double`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::FixtureSet;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest,
    LinkSession, OutputKind, PeregrineLinker, PeregrinePin, PgrLinkOptions, verify_identity,
};

/// A minimal successful tool response.
fn ok_response() -> ToolResponse {
    ToolResponse::plain(0, Vec::new(), Vec::new())
}

/// The HM-26 link key identity inputs for the demo root.
fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "example-toolchain".to_owned(),
        sdk_fingerprint: None,
        backend: BackendConfig::Auto,
    }
}

fn ld_path(root: &Path) -> PathBuf {
    root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

fn pgr_path(root: &Path) -> PathBuf {
    root.join("tools/pgr")
}

/// Writes the ld64-family `-dependency_info` record the decoder consumes
/// (the opcode rows sorted by `(opcode, path)`, peregrine README M60).
fn dependency_info_record(linker_version: &str, inputs: &[&str], outputs: &[&str]) -> Vec<u8> {
    let mut record = Vec::new();
    record.extend_from_slice(&0u32.to_le_bytes());
    record.extend_from_slice(&1u16.to_le_bytes());
    record.extend_from_slice(&0u16.to_le_bytes());
    record.extend_from_slice(&3u16.to_le_bytes());
    record.extend_from_slice(b"pgr");
    record.extend_from_slice(&0u32.to_le_bytes());
    let mut rows: Vec<(u8, &str)> = vec![(0x00, linker_version)];
    rows.extend(inputs.iter().map(|path| (0x10, *path)));
    rows.extend(outputs.iter().map(|path| (0x40, *path)));
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    for (kind, path) in rows {
        record.push(kind);
        record.push(0);
        record.extend_from_slice(
            &u16::try_from(path.len())
                .expect("path length")
                .to_le_bytes(),
        );
        record.extend_from_slice(path.as_bytes());
    }
    record
}

/// The scripted §5.4 tools: pgr answers its version probe with `version`
/// and links (writing the machine-readable outputs beside the image);
/// ld answers `-V` and links. Outputs land at the paths the demo
/// requests.
fn fake_script(root: &Path, version: &str, green: bool, fx: &FixtureSet) -> FakeDriver {
    let ld = ld_path(root);
    let pgr = pgr_path(root);
    let linked = macho_object(b"hobereau demo link output").expect("fixture fits");
    let probe_object = fx.object.clone();
    let version_stdout = format!("pgr {version} (peregrine)\n");
    let time_json = br#"{"rows":[{"phase":"parse","detail":"objects","wall_us":1200,"permille":250},{"phase":"resolve","detail":"symbols","wall_us":2400,"permille":500},{"phase":"layout","detail":"segments","wall_us":1200,"permille":250}],"notes":["resolve-reuse fallback"]}"#;
    let trace = br#"{"traceEvents":[{"ph":"X","name":"Resolve","cat":"link","ts":100,"dur":900,"tid":1},{"ph":"X","name":"Layout","cat":"link","ts":1000,"dur":400,"tid":1}]}"#;
    let dep_info = dependency_info_record(
        &version_stdout,
        &["build/obj/main.o"],
        &["build/verify/a/app", "build/verify/b/app", "build/bin/app"],
    );
    // The HM-26 argv is root-independent: `-o` values are repo-relative.
    FakeDriver::new(vec![
        ScriptStep::new(
            &[pgr.display().to_string().as_str(), "--version"],
            ToolResponse::plain(
                i32::from(!green),
                version_stdout.as_bytes().to_vec(),
                b"probe failed".to_vec(),
            ),
        ),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-V"],
            ToolResponse::plain(0, b"PROJECT:ld64-64.2 (fake)\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(&[pgr.display().to_string().as_str(), "-o"], ok_response())
            .creates(root.join("build/verify/a/app"), linked.clone())
            .creates(root.join("build/verify/b/app"), linked.clone())
            .creates(root.join("build/bin/app"), linked.clone())
            .creates(
                root.join("build/probe/peregrine/fixture.o"),
                probe_object.clone(),
            )
            .creates(
                root.join("build/probe/peregrine/linked.out"),
                linked.clone(),
            )
            .creates(root.join("build/pgr/time.json"), time_json.to_vec())
            .creates(root.join("build/pgr/trace.json"), trace.to_vec())
            .creates(root.join("build/bin/app.depend-info"), dep_info),
        ScriptStep::new(&[ld.display().to_string().as_str(), "-o"], ok_response())
            .creates(root.join("build/verify/a/app"), linked.clone())
            .creates(root.join("build/verify/b/app"), linked.clone())
            .creates(root.join("build/bin/app"), linked.clone())
            .creates(root.join("build/probe/ld64/fixture.o"), probe_object)
            .creates(root.join("build/probe/ld64/linked.out"), linked),
    ])
}

/// The full-option HM-27 surface for the demo root: the cache lane under
/// `<cache>/pgr-cache`, the verify gate, the machine outputs and the
/// `peregrine.lock` pin.
fn pgr_options(root: &Path) -> PgrLinkOptions {
    let pin = PeregrinePin::load(root).expect("the pin loads");
    PgrLinkOptions {
        cache_dir: Some(PathBuf::from("cache/pgr-cache")),
        verify_gate: true,
        time_json: Some(PathBuf::from("build/pgr/time.json")),
        trace: Some(PathBuf::from("build/pgr/trace.json")),
        strict_probe: false,
        pin,
    }
}

/// One link request for the demo app, addressed at `output_rel`.
fn request(output_rel: &str, with_dep_info: bool) -> LinkRequest {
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
        search_paths: Vec::new(),
        sdk_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: with_dep_info.then(|| PathBuf::from("build/bin/app.depend-info")),
        output: PathBuf::from(output_rel),
        flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
        mergeable_libraries: false,
    }
}

/// The journal's event kinds, parsed as JSON (the A2/A4 evidence).
fn journal_events(cache: &Path, build_id: &str) -> Vec<String> {
    let path = cache.join("journals").join(format!("{build_id}.ndjson"));
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).expect("journal is JSON");
            match value["kind"].as_str().unwrap_or_default() {
                "fallback" => format!(
                    "{} backend={} reason={}",
                    value["kind"], value["backend"], value["reason"]
                ),
                "link_phase" => format!(
                    "{} phase={} wall_us={} permille={}",
                    value["kind"], value["phase"], value["wall_us"], value["permille"]
                ),
                "link_phase_note" => format!("{} note={}", value["kind"], value["note"]),
                "link_trace_span" => format!(
                    "{} name={} dur_us={}",
                    value["kind"], value["name"], value["dur_us"]
                ),
                "link_dependency_info" => format!(
                    "{} inputs={}",
                    value["kind"],
                    serde_json::to_string(&value["inputs"]).expect("array renders")
                ),
                "link_backend" => format!(
                    "{} backend={} phase={}",
                    value["kind"], value["backend"], value["phase"]
                ),
                other => other.to_owned(),
            }
        })
        .collect()
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-link-example-{}", std::process::id()));
    let cache = root.join("cache");
    std::fs::create_dir_all(root.join("build/obj")).expect("worktree is creatable");
    std::fs::write(root.join("build/obj/main.o"), b"the object input").expect("object writable");
    std::fs::write(root.join("peregrine.lock"), b"1.2.3\n").expect("pin writable");

    let fx = FixtureSet::build().expect("probe fixtures build");
    let driver = Arc::new(fake_script(&root, "1.2.3", true, &fx)) as Arc<dyn ToolDriver>;
    let session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&driver)),
        peregrine: Some(PeregrineLinker::with_options(
            pgr_path(&root),
            root.clone(),
            Arc::clone(&driver),
            pgr_options(&root),
        )),
        journal: &hbr_events::Journal::open(
            &cache,
            &hbr_events::BuildId::parse("pgr-green").expect("id"),
        )
        .expect("journal opens"),
        key_config: key_config(&root),
    };

    // A3: verify double-links the same request into two outputs and
    // compares digests; equality sets byte_identity = Some(true). The
    // machine outputs ride the run: the time-json report parses into
    // link_phase events (A4) and the dependency-info record decodes
    // against the declared inputs (A5).
    let output = verify_identity(
        &session,
        BackendConfig::Auto,
        &request("build/verify/a/app", true),
        &request("build/verify/b/app", true),
        &fx,
    )
    .expect("the double link verifies");
    println!(
        "verify: digest {} byte_identity {:?}",
        output.digest[..16].to_owned(),
        output.byte_identity
    );
    let report = output.time_report.as_ref().expect("the report parses");
    println!(
        "time-json: {} rows ({} us total), notes {:?}",
        report.rows.len(),
        report.rows.iter().map(|row| row.wall_us).sum::<u64>(),
        report.notes
    );
    let dep_info = output.dependency_info.as_ref().expect("the record decodes");
    println!(
        "dependency_info: version {}, inputs {:?}",
        dep_info.linker_version, dep_info.inputs
    );
    for event in journal_events(&cache, "pgr-green") {
        println!("journal: {event}");
    }

    // The pin drift (a repo pinning another release) and the upstream
    // gap (a pgr below the contract minimum) both fall back under `auto`
    // with their explicit reason event. The gap pass pins the probed
    // (old) version so the drift gate passes and the gap gate fires.
    for (build_id, version, pinned) in [
        ("pin-drift", "1.2.3", "9.9.9"),
        ("upstream-gap", "0.21.0", "0.21.0"),
    ] {
        fallback_pass(&root, &cache, &fx, build_id, version, pinned);
    }

    // A1: forced peregrine on a red probe fails closed — never a
    // fallback.
    std::fs::write(root.join("peregrine.lock"), b"1.2.3\n").expect("pin writable");
    let red_driver = Arc::new(fake_script(&root, "1.2.3", false, &fx)) as Arc<dyn ToolDriver>;
    let red_journal =
        hbr_events::Journal::open(&cache, &hbr_events::BuildId::parse("pgr-red").expect("id"))
            .expect("journal opens");
    let red_session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&red_driver)),
        peregrine: Some(PeregrineLinker::with_options(
            pgr_path(&root),
            root.clone(),
            Arc::clone(&red_driver),
            pgr_options(&root),
        )),
        journal: &red_journal,
        key_config: key_config(&root),
    };
    let error = red_session
        .link(
            BackendConfig::Peregrine,
            &request("build/bin/app", false),
            &fx,
        )
        .expect_err("forced peregrine fails closed on a red probe");
    println!("forced peregrine: {} {}", error.code(), error.message());
    println!("remediation: {}", error.remediation());

    let _ = std::fs::remove_dir_all(&root);
}

/// One fallback pass: a session whose `peregrine.lock` pins `pinned`
/// against a probed `version` — `auto` falls back to ld64 with the typed
/// reason event (the pin drift or the upstream gap) and the journal is
/// printed.
fn fallback_pass(
    root: &Path,
    cache: &Path,
    fx: &FixtureSet,
    build_id: &str,
    version: &str,
    pinned: &str,
) {
    std::fs::write(root.join("peregrine.lock"), format!("{pinned}\n")).expect("pin writable");
    let driver = Arc::new(fake_script(root, version, true, fx)) as Arc<dyn ToolDriver>;
    let journal =
        hbr_events::Journal::open(cache, &hbr_events::BuildId::parse(build_id).expect("id"))
            .expect("journal opens");
    let drifted = LinkSession {
        ld64: Ld64Linker::new(ld_path(root), root.to_path_buf(), Arc::clone(&driver)),
        peregrine: Some(PeregrineLinker::with_options(
            pgr_path(root),
            root.to_path_buf(),
            Arc::clone(&driver),
            pgr_options(root),
        )),
        journal: &journal,
        key_config: key_config(root),
    };
    drifted
        .link(BackendConfig::Auto, &request("build/bin/app", false), fx)
        .expect("auto falls back with the typed reason");
    for event in journal_events(cache, build_id) {
        println!("journal: {event}");
    }
}
