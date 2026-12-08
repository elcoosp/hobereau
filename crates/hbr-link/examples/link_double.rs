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

use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::FixtureSet;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkRequest,
    LinkSession, OutputKind, PeregrineLinker, verify_identity,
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

/// The scripted §5.4 tools: pgr answers its version probe and links; ld
/// answers `-V` and links. Outputs land at the paths the demo requests.
fn fake_script(root: &Path, pgr_green: bool, fx: &FixtureSet) -> FakeDriver {
    let ld = ld_path(root);
    let pgr = pgr_path(root);
    let linked = macho_object(b"hobereau demo link output").expect("fixture fits");
    let probe_object = fx.object.clone();
    // The HM-26 argv is root-independent: `-o` values are repo-relative.
    FakeDriver::new(vec![
        ScriptStep::new(
            &[pgr.display().to_string().as_str(), "--version"],
            ToolResponse::plain(
                i32::from(!pgr_green),
                b"pgr 1.2.3 (peregrine)\n".to_vec(),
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
fn request(_root: &Path, output_rel: &str) -> LinkRequest {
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
        dependency_info: None,
        output: PathBuf::from(output_rel),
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
                value["kind"], value["backend"], value["reason"]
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
        journal: &hbr_events::Journal::open(
            &cache,
            &hbr_events::BuildId::parse("auto-green").expect("id"),
        )
        .expect("journal opens"),
        key_config: key_config(&root),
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
    let red_journal =
        hbr_events::Journal::open(&cache, &hbr_events::BuildId::parse("auto-red").expect("id"))
            .expect("journal opens");
    let red_session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&red_driver)),
        peregrine: Some(PeregrineLinker::new(
            pgr_path(&root),
            root.clone(),
            Arc::clone(&red_driver),
        )),
        journal: &red_journal,
        key_config: key_config(&root),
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
