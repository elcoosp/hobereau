//! HM-26 demo (milestones/HM-26.md): the typed link request surface, the
//! root-independent ld64 argv synthesis (A3), the A.6 `link`-domain key
//! (A2) and the unknown-flag refusal (A1) — all over the scripted
//! [`FakeDriver`] (zero real tool invocations on Linux).
//!
//! The demo builds one maximal request (every scope noun: dylib kinds,
//! framework kinds, tbd, static, search paths, rpath, exports, order
//! file, dead strip, map, dependency info), prints the synthesized argv
//! and its key, links it through a journaled session against a fake ld,
//! then shows the two cache-relevant behaviors: the same request keys
//! identically (a no-op rebuild) and reordering the archive inputs moves
//! the key (A2). It closes with the A1 refusal and the hidden-framework
//! refusal (the kind ld64 cannot spell).
//!
//! Run with: `cargo run -p hbr-link --example link_ld64_fake`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_events::{BuildId, Journal};
use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, FixtureSet, ScriptStep, macho_object};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkError, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary,
    LinkRequest, LinkSession, OutputKind, SearchPath, SearchPathKind, build_ld64_argv, link_key,
};

/// The maximal HM-26 request: every scope noun exercised, all paths
/// repo-relative (A3).
fn request() -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs: vec![
            LinkInput {
                token: PathToken::new("build/obj/main.o").expect("valid token"),
                digest: "11".repeat(32),
            },
            LinkInput {
                token: PathToken::new("build/obj/libextra.a").expect("valid token"),
                digest: "22".repeat(32),
            },
        ],
        libraries: vec![
            LinkLibrary::Dylib {
                name: "System".to_owned(),
            },
            LinkLibrary::Framework {
                name: "Foundation".to_owned(),
            },
            LinkLibrary::FrameworkWeak {
                name: "UIKit".to_owned(),
            },
            LinkLibrary::Tbd {
                token: PathToken::new("stubs/Foo.tbd").expect("valid token"),
            },
            LinkLibrary::Static {
                token: PathToken::new("vendor/libzzz.a").expect("valid token"),
            },
        ],
        search_paths: vec![
            SearchPath {
                kind: SearchPathKind::Library,
                token: PathToken::new("vendor/lib").expect("valid token"),
            },
            SearchPath {
                kind: SearchPathKind::Framework,
                token: PathToken::new("vendor/frameworks").expect("valid token"),
            },
        ],
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: vec!["@loader_path/../Frameworks".to_owned()],
        install_name: None,
        exports: Some(PathToken::new("exports/app.exp").expect("valid token")),
        order_file: Some(PathToken::new("order/app.order").expect("valid token")),
        map: Some(PathBuf::from("build/bin/app.map")),
        dependency_info: Some(PathBuf::from("build/bin/app.depend-info")),
        output: PathBuf::from("build/bin/app"),
        flags: LinkFlags::parse(&["-dead_strip".to_owned(), "-ObjC".to_owned()])
            .expect("known flags"),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// The link key identity inputs for the demo root.
fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "demo-toolchain-fingerprint".to_owned(),
        sdk_fingerprint: Some("demo-sdk-fingerprint".to_owned()),
        backend: BackendConfig::Ld64,
    }
}

/// The scripted fake ld: one step per `-o` value, writing a real Mach-O
/// fixture at the output path (the argv carries repo-relative values per
/// A3).
fn fake_ld(root: &Path) -> FakeDriver {
    let ld = ld_path(root);
    let output_bytes = macho_object(b"hm-26 ld64 fake demo link").expect("fixture fits");
    FakeDriver::new(vec![
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o", "build/bin/app"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(root.join("build/bin/app"), output_bytes),
    ])
}

fn ld_path(root: &Path) -> PathBuf {
    root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

/// The journal's event list (the A2 evidence): kind, key prefix, backend.
/// Takes the journal by value — [`Journal::close`] drains and closes it.
fn journal_events(journal: Journal) -> Vec<String> {
    let path = journal.path().to_path_buf();
    journal.close().expect("journal drains and closes");
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let value: serde_json::Value = serde_json::from_str(line).expect("journal is JSON");
            let key = value["key"].as_str().unwrap_or("");
            format!(
                "{} key={} backend={}",
                value["kind"],
                &key[..key.len().min(28)],
                value["backend"]
            )
        })
        .collect()
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-link-hm26-{}", std::process::id()));
    std::fs::create_dir_all(root.join("build/obj")).expect("worktree is creatable");
    std::fs::write(root.join("build/obj/main.o"), b"the main object").expect("object writable");
    std::fs::write(
        root.join("build/obj/libextra.a"),
        b"the extra archive input",
    )
    .expect("archive writable");

    // 1. The synthesized argv (A3: root-independent, golden-stable order).
    let argv = build_ld64_argv(Path::new("ld"), &request()).expect("the request synthesizes");
    println!("argv ({} elements):", argv.len());
    for element in &argv {
        println!("  {element}");
    }

    // 2. The A.6 link key (A2).
    let fx = FixtureSet::build().expect("probe fixtures build");
    let key = link_key(&request(), &key_config(&root)).expect("the request keys");
    println!("key: {key}");

    // 3. The journaled link through the real session seam (fake ld).
    let driver = Arc::new(fake_ld(&root)) as Arc<dyn ToolDriver>;
    let journal = Journal::open(
        &root.join("cache"),
        &BuildId::parse("hm-26-demo").expect("id"),
    )
    .expect("journal opens");
    let session = LinkSession {
        ld64: Ld64Linker::new(ld_path(&root), root.clone(), Arc::clone(&driver)),
        peregrine: None,
        journal: &journal,
        key_config: key_config(&root),
    };
    let output = session
        .link(BackendConfig::Ld64, &request(), &fx)
        .expect("the fake ld links");
    println!(
        "linked: {} digest {}",
        output.path.display(),
        &output.digest[..16]
    );
    drop(session);
    for event in journal_events(journal) {
        println!("journal: {event}");
    }

    // 4. Reordering the archive inputs moves the key (A2).
    let mut reordered = request();
    reordered.inputs.reverse();
    let reordered_key =
        link_key(&reordered, &key_config(&root)).expect("the reordered request keys");
    println!("reordered key: {reordered_key}");
    assert_ne!(
        key.digest_hex(),
        reordered_key.digest_hex(),
        "A2: reordering archive inputs changes the key"
    );

    // 5. The A1 refusal: unknown flags are refused with a fix string.
    let error =
        LinkFlags::parse(&["-frobnicate".to_owned()]).expect_err("unknown flags are refused (A1)");
    let diagnostic = error.diagnostic();
    println!("A1 refusal: {} {}", diagnostic.code(), diagnostic.message());

    // 6. The hidden-framework refusal: ld64 cannot spell the kind.
    let mut hidden = request();
    hidden.libraries.push(LinkLibrary::FrameworkHidden {
        name: "Secret".to_owned(),
    });
    let Err(LinkError::LibraryKindUnsupported { kind, .. }) =
        build_ld64_argv(Path::new("ld"), &hidden)
    else {
        panic!("hidden frameworks are refused with a fix string")
    };
    println!("hidden-framework refusal: HBR-0708 kind={kind}");

    let _ = std::fs::remove_dir_all(&root);
}
