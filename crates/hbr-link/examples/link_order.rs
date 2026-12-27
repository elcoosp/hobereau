//! HM-49 demo (milestones/HM-49.md): the deterministic link inputs and
//! the correct propagation of linker semantics, end-to-end over the
//! §5.5 seam — the canonical input order with the stable tie-break (A1:
//! permuting the declaration order of independent deps moves neither the
//! argv nor the A.6 key), the static-library framework propagation onto
//! the dependent's link line (A2), the typed `-ObjC`/`-force_load`/
//! `-all_load` flag surface appearing only when modeled (A3), and the
//! `LC_LINKER_OPTION` autolink capability probe with its typed refusals
//! (A4: peregrine gap `pgr-linker-option`, mergeable libraries) — every
//! refusal backed by the HBR registry. Zero real tools: the objects are
//! real Mach-O bytes from the fixtures crate and the driver is scripted.
//!
//! Run with: `cargo run -p hbr-link --example link_order`

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_exec::ToolDriver;
use hbr_fixtures::{
    FakeDriver, FixtureSet, ScriptStep, macho_object_with_linker_options, macho_object_with_symbols,
};
use hbr_fs::PathToken;
use hbr_link::{
    BackendConfig, Ld64Linker, LinkFlags, LinkInput, LinkKeyConfig, LinkLibrary, LinkOrderEdge,
    LinkRequest, LinkSession, LinkerId, OutputKind, PeregrineLinker, StaticLibDeclarations,
    autolink_decision, build_ld64_argv, link_key, mergeable_decision,
    propagate_static_lib_declarations, scan_autolink_entries,
};

/// The demo key identity inputs (§5.2: root, fingerprints, backend).
fn key_config(root: &Path) -> LinkKeyConfig {
    LinkKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "example-toolchain".to_owned(),
        sdk_fingerprint: None,
        backend: BackendConfig::Auto,
    }
}

/// One input with a distinct per-index digest.
fn input(rel: &str, index: usize) -> LinkInput {
    LinkInput {
        token: PathToken::new(rel).expect("valid token"),
        digest: format!("{index:064}"),
    }
}

/// The demo dependent request: an executable over declared inputs.
fn request_with(inputs: Vec<LinkInput>) -> LinkRequest {
    LinkRequest {
        output_kind: OutputKind::Execute,
        arch: "arm64".to_owned(),
        inputs,
        libraries: Vec::new(),
        search_paths: Vec::new(),
        sdk_root: None,
        toolchain_root: None,
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
        rpaths: Vec::new(),
        install_name: None,
        exports: None,
        order_file: None,
        map: None,
        dependency_info: None,
        output: PathBuf::from("build/bin/app"),
        flags: LinkFlags::empty(),
        platform_flags: Vec::new(),
        mergeable_libraries: false,
        bundle_loader: None,
        sectcreate_plist: None,
    }
}

/// A1: the canonical input order — two declaration permutations of
/// independent deps canonicalize into the same request, so the argv and
/// the A.6 key agree on both; declared edges then place dependencies
/// after their dependents (the single-pass static-archive order).
fn demo_canonical_order(root: &Path) {
    println!("== A1: deterministic link inputs ==");
    let declared = request_with(vec![
        input("build/obj/main.o", 0),
        input("vendor/libB.a", 1),
        input("vendor/libA.a", 2),
    ]);
    let permuted = request_with(vec![
        input("vendor/libA.a", 2),
        input("vendor/libB.a", 1),
        input("build/obj/main.o", 0),
    ]);
    let first = declared.with_canonical_input_order(&[]).expect("orders");
    let second = permuted.with_canonical_input_order(&[]).expect("orders");
    let argv_first = build_ld64_argv(Path::new("ld"), &first).expect("synthesizes");
    let argv_second = build_ld64_argv(Path::new("ld"), &second).expect("synthesizes");
    let key_first = link_key(&first, &key_config(root)).expect("keys");
    let key_second = link_key(&second, &key_config(root)).expect("keys");
    assert_eq!(
        argv_first, argv_second,
        "A1: the argv is permutation-stable"
    );
    assert_eq!(
        key_first.digest_hex(),
        key_second.digest_hex(),
        "A1: the key is permutation-stable"
    );
    println!("canonical inputs: {argv_first:?}");
    println!(
        "key: {} (identical for both permutations)",
        key_first.digest_hex()
    );

    let topo = request_with(vec![
        input("build/obj/main.o", 0),
        input("vendor/libB.a", 1),
        input("vendor/libA.a", 2),
    ])
    .with_canonical_input_order(&[
        LinkOrderEdge {
            dependent: 0,
            dependency: 1,
        },
        LinkOrderEdge {
            dependent: 1,
            dependency: 2,
        },
    ])
    .expect("the graph orders");
    println!(
        "topological argv tail: {:?}",
        topo.inputs
            .iter()
            .map(|i| i.token.as_path().display().to_string())
            .collect::<Vec<_>>()
    );
}

/// A2 + A3: the static library declares a framework and `-ObjC`/`-force_load`;
/// the dependent's link line gains them (A2 golden in the test suite).
fn demo_propagation() {
    println!("\n== A2/A3: propagation and typed flags ==");
    let dependent = request_with(vec![input("build/obj/main.o", 0)]);
    let dependent = LinkRequest {
        libraries: vec![
            LinkLibrary::Static {
                token: PathToken::new("vendor/libUI.a").expect("token"),
            },
            LinkLibrary::Framework {
                name: "AppKit".to_owned(),
            },
        ],
        ..dependent
    };
    let lib_ui = StaticLibDeclarations {
        archive: PathToken::new("vendor/libUI.a").expect("token"),
        libs: vec![LinkLibrary::Framework {
            name: "Foo".to_owned(),
        }],
        flags: LinkFlags::parse(&[
            "-ObjC".to_owned(),
            "-force_load".to_owned(),
            "vendor/libUI.a".to_owned(),
        ])
        .expect("the modeled flags parse"),
    };
    let propagated = propagate_static_lib_declarations(&dependent, &[lib_ui]).expect("propagates");
    let argv = build_ld64_argv(Path::new("ld"), &propagated).expect("synthesizes");
    println!("propagated argv: {argv:?}");
}

/// A4: the autolink scan over the real object bytes, the per-backend
/// capability probe and the typed refusals (gap `pgr-linker-option`,
/// mergeable libraries).
fn demo_autolink(root: &Path) {
    println!("\n== A4: `LC_LINKER_OPTION` autolink ==");
    let autolink_req = request_with(vec![input("build/obj/autolink.o", 3)]);
    let entries = scan_autolink_entries(root, &autolink_req).expect("the objects scan");
    for entry in &entries {
        println!("entry: {}: {:?}", entry.object, entry.option);
    }
    assert!(
        autolink_decision(&entries, LinkerId::Ld64).is_ok(),
        "ld64 honors the entries"
    );
    let refusal = autolink_decision(&entries, LinkerId::Peregrine)
        .expect_err("peregrine's v0.22 contract does not document the entries");
    println!("refusal: {}", refusal.diagnostic().message());
    println!("remediation: {}", refusal.diagnostic().remediation());

    let mergeable_req = LinkRequest {
        platform_flags: Vec::new(),
        mergeable_libraries: true,
        bundle_loader: None,
        sectcreate_plist: None,
        ..request_with(vec![input("build/obj/plain.o", 4)])
    };
    let refusal = mergeable_decision(&mergeable_req, LinkerId::Ld64)
        .expect_err("phase 1 carries no mergeable capability");
    println!(
        "refusal: {} ({})",
        refusal.diagnostic().message(),
        refusal.diagnostic().code()
    );
}

/// The session seam: the same gate runs inside every journaled link —
/// auto falls back to the honoring backend with an explicit reason
/// event; forced peregrine fails closed with `HBR-0727`.
fn demo_session_gate(root: &Path, fx: &FixtureSet) {
    println!("\n== the session gate ==");
    let ld = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld");
    let pgr = root.join("tools/pgr");
    let response_ok = || hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new());
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-V"],
            hbr_exec::ToolResponse::plain(0, b"PROJECT:ld64-64.2 (fake)\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &[pgr.display().to_string().as_str(), "--version"],
            hbr_exec::ToolResponse::plain(0, b"pgr (Peregrine) 0.22.0\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &[
                pgr.display().to_string().as_str(),
                "-o",
                "build/probe/peregrine/linked.out",
            ],
            response_ok(),
        )
        .creates(
            root.join("build/probe/peregrine/linked.out"),
            macho_object_with_symbols(b"probe link bytes").expect("fixture fits"),
        ),
        ScriptStep::new(
            &[ld.display().to_string().as_str(), "-o", "build/bin/app"],
            response_ok(),
        )
        .creates(
            root.join("build/bin/app"),
            macho_object_with_symbols(b"fallback link bytes").expect("fixture fits"),
        ),
    ]));
    let journal = hbr_events::Journal::open(
        &root.join("cache"),
        &hbr_events::BuildId::parse("example").expect("id"),
    )
    .expect("journal opens");
    let session = LinkSession {
        ld64: Ld64Linker::new(ld, root.to_path_buf(), Arc::clone(&driver)),
        peregrine: Some(PeregrineLinker::new(
            pgr,
            root.to_path_buf(),
            Arc::clone(&driver),
        )),
        journal: &journal,
        key_config: key_config(root),
    };
    let autolink_req = request_with(vec![input("build/obj/autolink.o", 3)]);
    let output = session
        .link(BackendConfig::Auto, &autolink_req, fx)
        .expect("auto falls back to the honoring backend");
    println!(
        "auto + autolink entries: linked {} through the ld64 fallback (see the journal's \
         fallback event)",
        output.path.display()
    );
    let forced = session.link(BackendConfig::Peregrine, &autolink_req, fx);
    let refusal = forced.expect_err("forced peregrine fails closed on the capability gap");
    println!(
        "forced peregrine: {} ({})",
        refusal.message(),
        refusal.code()
    );
}

fn main() {
    let root = std::env::temp_dir().join(format!(
        "hbr-link-example-link-order-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root is creatable");
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir is creatable");

    // The demo object bytes: a plain object and an autolink-carrying one
    // (a real LC_LINKER_OPTION command, parsed for real by the scan).
    let plain = macho_object_with_symbols(b"example plain object").expect("fixture fits");
    let autolink =
        macho_object_with_linker_options(&["-framework", "ExampleKit"]).expect("fixture fits");
    std::fs::write(root.join("build/obj/plain.o"), &plain).expect("object written");
    std::fs::write(root.join("build/obj/autolink.o"), autolink).expect("object written");

    let fx = FixtureSet::build().expect("fixtures");
    demo_canonical_order(&root);
    demo_propagation();
    demo_autolink(&root);
    demo_session_gate(&root, &fx);
    let _ = std::fs::remove_dir_all(&root);
}
