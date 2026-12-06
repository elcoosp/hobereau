//! HM-10 demo (docs/ARCHITECTURE.md §12): the double-link verify over the
//! §5.5 backend policy — `auto` probes the scripted peregrine `pgr`
//! subprocess (CLI only, §2 firewall), links the same request twice into
//! distinct outputs and compares digests (`byte_identity = Some(true)`),
//! with every backend choice journalled per §9 (A2). A second pass with a
//! red peregrine probe demonstrates the auto fallback to ld64 with an
//! explicit reason event, and a forced-peregrine pass with a red probe
//! fails closed (A1).
//!
//! Run with: `cargo run -p hbr-link --example link_double`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_fixtures::FixtureSet;
use hbr_fixtures::{FakeDriver, ScriptStep, ToolResponse, macho_object};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkRequest, LinkSession, OutputKind,
    PeregrineLinker, verify_identity,
};
use hbr_toolchain::ToolDriver;

/// A minimal successful tool response.
fn ok_response() -> ToolResponse {
    ToolResponse {
        exit: 0,
        stdout: Vec::new(),
        stderr: Vec::new(),
        ..Default::default()
    }
}

/// The scripted §5.4 tools: pgr answers its version probe and links; ld
/// answers `-V` and links. Outputs land at the paths the demo requests.
fn fake_script(root: &Path, pgr_green: bool, fx: &FixtureSet) -> FakeDriver {
    let ld = ld_path(root);
    let pgr = pgr_path(root);
    let linked = macho_object(b"hobereau demo link output").expect("fixture fits");
    let probe_object = fx.object.clone();
    FakeDriver::new(vec![
        ScriptStep::new(
            &[pgr.display().to_string().as_str(), "--version"],
            ToolResponse {
                exit: i32::from(!pgr_green),
                stdout: b"pgr 1.2.3 (peregrine)\n".to_vec(),
                stderr: b"probe failed".to_vec(),

                ..Default::default()
            },
        ),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-V"],
            ToolResponse {
                exit: 0,
                stdout: b"PROJECT:ld64-64.2 (fake)\n".to_vec(),
                stderr: Vec::new(),

                ..Default::default()
            },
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
            ),
        ScriptStep::new(&[ld.display().to_string().as_str(), "-o"], ok_response())
            .creates(root.join("build/verify/a/app"), linked.clone())
            .creates(root.join("build/verify/b/app"), linked.clone())
            .creates(root.join("build/bin/app"), linked.clone())
            .creates(root.join("build/probe/ld64/fixture.o"), probe_object)
            .creates(root.join("build/probe/ld64/linked.out"), linked),
    ])
}

fn ld_path(root: &Path) -> PathBuf {
    root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

fn pgr_path(root: &Path) -> PathBuf {
    root.join("tools/pgr")
}

/// One link request for the demo app, addressed at `output_rel`.
fn request(root: &Path, output_rel: &str) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        inputs: vec![LinkInput {
            token: PathToken::new("build/obj/main.o").expect("valid token"),
            digest: "0".repeat(64),
        }],
        libraries: vec!["-lSystem".to_owned()],
        sdk_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        output: root.join(output_rel),
        flags: LinkFlags::parse(&["-dead_strip".to_owned()]).expect("known flag"),
    }
}

/// The journal's event list, parsed as JSON (the A2 evidence).
fn journal_events(cache: &Path, build_id: &str) -> Vec<String> {
    let path = cache.join("journals").join(format!("{build_id}.ndjson"));
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).expect("journal is JSON");
            format!(
                "{} backend={} reason={}",
                value["event"], value["backend"], value["reason"]
            )
        })
        .collect()
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-link-example-{}", std::process::id()));
    let cache = root.join("cache");
    std::fs::create_dir_all(root.join("build/obj")).expect("worktree is creatable");
    std::fs::write(root.join("build/obj/main.o"), b"the object input").expect("object writable");

    let fx = FixtureSet::build().expect("probe fixtures build");
    let driver = Arc::new(fake_script(&root, true, &fx)) as Arc<dyn ToolDriver>;
    let session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&driver)),
        peregrine: Some(PeregrineLinker::new(
            pgr_path(&root),
            root.clone(),
            Arc::clone(&driver),
        )),
        journal: &hbr_graph::Journal::open(&cache, "auto-green").expect("journal opens"),
        build_id: "auto-green".to_owned(),
    };

    // A3: verify double-links the same request into two outputs and
    // compares digests; equality sets byte_identity = Some(true).
    let output = verify_identity(
        &session,
        BackendConfig::Auto,
        &request(&root, "build/verify/a/app"),
        &request(&root, "build/verify/b/app"),
        &fx,
    )
    .expect("the double link verifies");
    println!(
        "verify: digest {} byte_identity {:?}",
        output.digest[..16].to_owned(),
        output.byte_identity
    );
    for event in journal_events(&cache, "auto-green") {
        println!("journal: {event}");
    }

    // A2 (fallback) and A1 (fail closed) against a red peregrine probe.
    let red_driver = Arc::new(fake_script(&root, false, &fx)) as Arc<dyn ToolDriver>;
    let red_journal = hbr_graph::Journal::open(&cache, "auto-red").expect("journal opens");
    let red_session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&red_driver)),
        peregrine: Some(PeregrineLinker::new(
            pgr_path(&root),
            root.clone(),
            Arc::clone(&red_driver),
        )),
        journal: &red_journal,
        build_id: "auto-red".to_owned(),
    };
    red_session
        .link(BackendConfig::Auto, &request(&root, "build/bin/app"), &fx)
        .expect("auto falls back to ld64");
    for event in journal_events(&cache, "auto-red") {
        println!("journal: {event}");
    }
    let error = red_session
        .link(
            BackendConfig::Peregrine,
            &request(&root, "build/bin/app"),
            &fx,
        )
        .expect_err("forced peregrine fails closed on a red probe");
    println!("forced peregrine: {} {}", error.code(), error.message());
    println!("remediation: {}", error.remediation());

    let _ = std::fs::remove_dir_all(&root);
}
