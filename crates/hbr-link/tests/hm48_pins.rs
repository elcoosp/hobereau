//! HM-48 pin tests (milestones/HM-48.md): every acceptance pin is quoted
//! verbatim above the test that encodes it, over the real seams — the
//! dsymutil action through the §5.4 [`FakeDriver`](hbr_fixtures::FakeDriver)
//! seam with the `object`-crate UUID parity check, the checkout-root leak
//! scan over the produced dwarf bytes, the cached dSYM consult over the
//! HM-10 [`hbr_cas::ActionCache`] (T2, zero real tools).

#![deny(missing_docs)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionCache, CasStore};
use hbr_events::BuildId;
use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, FixtureSet, ScriptStep, macho_dylib_with_uuid, macho_object};
use hbr_link::{
    BackendConfig, DsymKeyConfig, DsymRequest, DsymutilTool, StripDecision, StripPlan,
    StripRequest, StripStyle, StripTool, build_dsymutil_argv, build_strip_argv, debug_map_backend,
    dsym_cached, dsym_key, run_dsym, run_strip, strip_decision, upstream_gaps,
};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The binary UUID fixture (the UUID a real link emits into the
/// `LC_UUID` load command).
const BINARY_UUID: [u8; 16] = [
    0x10, 0x11, 0x12, 0x13, 0x14, 0x15, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x1b, 0x1c, 0x1d, 0x1e, 0x1f,
];
/// A different UUID (the mismatch case).
const OTHER_UUID: [u8; 16] = [
    0xa0, 0xa1, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xab, 0xac, 0xad, 0xae, 0xaf,
];

/// The dSYM request for the demo binary: one object input, the checkout
/// root remapped, the probed parallel linker capability on.
fn dsym_request(root: &Path) -> DsymRequest {
    DsymRequest {
        binary: "build/bin/HelloApp".to_owned(),
        binary_digest: blake3::hash(&macho_dylib_with_uuid(BINARY_UUID).expect("fixture fits"))
            .to_hex()
            .to_string(),
        output: "build/HelloApp.dSYM".to_owned(),
        objects: vec![(
            "build/obj/main.o".to_owned(),
            blake3::hash(b"object bytes").to_hex().to_string(),
        )],
        prefix_map: vec![(root.display().to_string(), "/remapped/toolchain".to_owned())],
        parallel_linker: true,
    }
}

/// The fake dsymutil environment: the tool path, the scripted step that
/// produces the dwarf fixture at the real bundle-relative layout and the
/// binary file on disk.
struct DsymEnv {
    /// The scratch root.
    root: PathBuf,
    /// The fake dsymutil tool.
    tool: DsymutilTool,
    /// The journal.
    journal: hbr_events::Journal,
}

/// Builds the dsymutil environment: the scripted dsymutil step creates
/// the dwarf at `build/HelloApp.dSYM/Contents/Resources/HelloApp.dwarf`
/// with `dwarf_uuid`.
fn dsym_env(label: &str, dwarf_uuid: [u8; 16]) -> DsymEnv {
    let root = scratch(label);
    let dsymutil = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/dsymutil");
    std::fs::create_dir_all(dsymutil.parent().expect("dsymutil dir")).expect("tool dir");
    let binary_bytes = macho_dylib_with_uuid(BINARY_UUID).expect("binary fixture fits");
    let binary_path = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(binary_path.parent().expect("bin dir")).expect("bin dir");
    std::fs::write(&binary_path, &binary_bytes).expect("binary written");
    let dwarf_bytes = macho_dylib_with_uuid(dwarf_uuid).expect("dwarf fixture fits");
    let dwarf_rel = "build/HelloApp.dSYM/Contents/Resources/HelloApp.dwarf";
    let mut step = ScriptStep::new(
        &[dsymutil.display().to_string().as_str()],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )
    .creates(dwarf_rel, dwarf_bytes);
    // The real dsymutil also writes the bundle's Info.plist.
    step = step.creates(
        "build/HelloApp.dSYM/Contents/Info.plist",
        b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>\n".to_vec(),
    );
    let driver = Arc::new(FakeDriver::new(vec![step]));
    let journal =
        hbr_events::Journal::open(&root.join("cache"), &BuildId::parse("hm48").expect("id"))
            .expect("journal opens");
    DsymEnv {
        tool: DsymutilTool::new(
            dsymutil,
            root.clone(),
            Arc::clone(&driver) as Arc<dyn ToolDriver>,
        ),
        root,
        journal,
    }
}

/// A1: "dSYM UUIDs equal the binary's UUIDs (object crate check)."
///
/// The dSYM action parses both Mach-O containers' `LC_UUID` load
/// commands with the `object` crate — the linked binary's UUIDs and the
/// produced dwarf's — and only a matching set passes. A dwarf carrying a
/// different UUID is refused with `HBR-0719`.
#[test]
fn a1_dsym_uuids_equal_the_binary_uuids_via_the_object_crate() {
    let env = dsym_env("hm48-a1", BINARY_UUID);
    let fx = FixtureSet::build().expect("fixtures build");
    let req = dsym_request(&env.root);
    let output = run_dsym(&env.tool, &req, &env.journal, &fx).expect("uuid parity passes");
    assert_eq!(
        output.dsym_dir,
        env.root.join("build/HelloApp.dSYM"),
        "the dSYM bundle assembles at the requested path"
    );
    assert_eq!(
        output.dwarf_path,
        env.root
            .join("build/HelloApp.dSYM/Contents/Resources/HelloApp.dwarf"),
        "the dwarf lands at the real bundle-relative layout"
    );
    assert_eq!(output.digest.len(), 64, "the dwarf digests");

    // The mismatch case: a dwarf with a different UUID is refused.
    let bad = dsym_env("hm48-a1-bad", OTHER_UUID);
    let bad_req = dsym_request(&bad.root);
    let error = run_dsym(&bad.tool, &bad_req, &bad.journal, &fx).expect_err("mismatch refuses");
    assert_eq!(error.code().to_string(), "HBR-0719");
}

/// A2: "dsymutil is invoked with an object prefix map so no checkout
/// root appears in the dSYM (scan)."
///
/// The synthesized argv carries one `--object-prefix-map <old=new>` per
/// remapped pair (checkout root to a root-independent placeholder) and,
/// when the toolchain probe reported the capability, `--linker=parallel`.
/// The action scans the produced dwarf bytes for every checkout-root
/// string in the map and refuses with `HBR-0720` when one leaks.
#[test]
fn a2_dsymutil_runs_with_an_object_prefix_map_and_no_root_leaks() {
    let env = dsym_env("hm48-a2", BINARY_UUID);
    let fx = FixtureSet::build().expect("fixtures build");
    let req = dsym_request(&env.root);

    // The argv shape: one prefix-map pair per mapping, the parallel
    // linker capability, the output pair and the binary last.
    let argv = build_dsymutil_argv(Path::new("dsymutil"), &req).expect("argv synthesizes");
    let map_position = argv
        .iter()
        .position(|arg| arg == "--object-prefix-map")
        .expect("the prefix map flag rides the argv");
    assert_eq!(
        argv[map_position + 1],
        format!("{}=/remapped/toolchain", env.root.display()),
        "the remap pair carries the checkout root and its placeholder"
    );
    assert!(
        argv.contains(&"--linker=parallel".to_owned()),
        "the probed parallel-linker capability rides the argv"
    );
    let output_position = argv.iter().position(|arg| arg == "-o").expect("-o rides");
    assert_eq!(argv[output_position + 1], "build/HelloApp.dSYM");
    assert_eq!(
        argv.last().expect("binary last"),
        "build/bin/HelloApp",
        "the binary rides repo-relative, never absolute"
    );

    // The scan: the happy-path dwarf (root-free bytes) passes.
    let output = run_dsym(&env.tool, &req, &env.journal, &fx).expect("no leak passes");

    // The leak case: a dwarf embedding the checkout root refuses.
    let leaky_root = scratch("hm48-a2-leak");
    let dsymutil = leaky_root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/dsymutil");
    std::fs::create_dir_all(dsymutil.parent().expect("dir")).expect("dir");
    let leaky_binary = leaky_root.join("build/bin/HelloApp");
    std::fs::create_dir_all(leaky_binary.parent().expect("bin dir")).expect("bin dir");
    std::fs::write(
        &leaky_binary,
        macho_dylib_with_uuid(BINARY_UUID).expect("binary fixture fits"),
    )
    .expect("binary written");
    let leaky_dwarf = {
        let mut bytes = macho_dylib_with_uuid(BINARY_UUID).expect("dwarf fixture fits");
        bytes.extend_from_slice(leaky_root.display().to_string().as_bytes());
        bytes
    };
    let step = ScriptStep::new(
        &[dsymutil.display().to_string().as_str()],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )
    .creates(
        "build/HelloApp.dSYM/Contents/Resources/HelloApp.dwarf",
        leaky_dwarf,
    );
    let driver = Arc::new(FakeDriver::new(vec![step]));
    let leaky_journal = hbr_events::Journal::open(
        &leaky_root.join("cache"),
        &BuildId::parse("hm48").expect("id"),
    )
    .expect("journal opens");
    let leaky_tool = DsymutilTool::new(
        dsymutil,
        leaky_root.clone(),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
    );
    let leaky_req = DsymRequest {
        prefix_map: vec![(leaky_root.display().to_string(), "/remapped".to_owned())],
        ..dsym_request(&leaky_root)
    };
    let leaky_fx = FixtureSet::build().expect("fixtures build");
    let error = run_dsym(&leaky_tool, &leaky_req, &leaky_journal, &leaky_fx)
        .expect_err("a leaked checkout root refuses");
    assert_eq!(error.code().to_string(), "HBR-0720");
    let _ = output;
    let _ = std::fs::remove_dir_all(&env.root);
    let _ = std::fs::remove_dir_all(&leaky_root);
}

/// A3: "The dSYM action is a cache hit when the binary and object
/// digests are unchanged."
///
/// The cached consult runs under the `dsym`-domain state key: the first
/// consult misses and stores the bundle manifest, the second consult —
/// with the binary and object inputs unchanged and the source binary
/// file deleted — hits and replays the bundle from the content store,
/// re-digesting to the same digest.
#[test]
fn a3_the_dsym_action_is_a_cache_hit_when_digests_are_unchanged() {
    let env = dsym_env("hm48-a3", BINARY_UUID);
    let fx = FixtureSet::build().expect("fixtures build");
    let req = dsym_request(&env.root);
    let cache_dir = env.root.join("cache/cas");
    let store = CasStore::open(&cache_dir).expect("store opens");
    let cache = ActionCache::open(&cache_dir).expect("cache opens");
    let key_config = DsymKeyConfig {
        root: env.root.clone(),
        toolchain_fingerprint: "tc-fp".to_owned(),
        sdk_fingerprint: String::new(),
    };
    let key = dsym_key(&req, &key_config).expect("key builds");

    let first = dsym_cached(
        &env.tool,
        &req,
        &key_config,
        &cache,
        &store,
        &env.journal,
        &fx,
    )
    .expect("first consult");
    assert!(!first.hit, "the first consult misses and runs dsymutil");
    assert_eq!(first.key, key, "the consult rides the dsym key");

    // The re-consult with unchanged digests is a cache hit — and the
    // source binary is gone, proving the hit path consults the store.
    let _ = std::fs::remove_dir_all(env.root.join("build/bin"));
    let second = dsym_cached(
        &env.tool,
        &req,
        &key_config,
        &cache,
        &store,
        &env.journal,
        &fx,
    )
    .expect("second consult");
    assert!(second.hit, "re-consulting unchanged digests is a cache hit");
    assert_eq!(second.output.digest, first.output.digest);
    assert!(
        second.output.dwarf_path.exists(),
        "the replay restores the dwarf"
    );
    let _ = std::fs::remove_dir_all(&env.root);
}

/// Closes a journal and parses its NDJSON lines into JSON values.
fn close_and_parse(journal: hbr_events::Journal) -> Vec<serde_json::Value> {
    let path = journal.path().to_path_buf();
    journal.close().expect("journal drains");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("json"))
        .collect()
}

/// A4: "Release builds strip per settings and journal the strip action."
///
/// The strip policy consults the lowered settings plan: a Release build
/// with `STRIP_INSTALLED_PRODUCT` (the Xcode Release default) strips
/// with the `STRIP_STYLE` flag and journals the strip action — typed
/// start/end events plus the settings-evidence extension event; a plan
/// with stripping disabled skips the action entirely (no driver
/// invocation).
#[test]
fn a4_release_builds_strip_per_settings_and_journal_the_strip_action() {
    // The policy: the Release default strips; an explicit NO skips.
    let release = StripPlan {
        strip_installed_product: true,
        deployment_postprocessing: true,
        strip_style: StripStyle::Debugging,
        configuration: "Release".to_owned(),
    };
    assert!(
        matches!(strip_decision(&release), StripDecision::Strip),
        "a Release plan with STRIP_INSTALLED_PRODUCT strips"
    );
    let disabled = StripPlan {
        strip_installed_product: false,
        deployment_postprocessing: false,
        strip_style: StripStyle::All,
        configuration: "Debug".to_owned(),
    };
    assert!(
        matches!(strip_decision(&disabled), StripDecision::Skip { .. }),
        "a Debug plan without STRIP_INSTALLED_PRODUCT skips"
    );

    // The journaled strip action through the §5.4 seam.
    let root = scratch("hm48-a4");
    let strip = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/strip");
    std::fs::create_dir_all(strip.parent().expect("strip dir")).expect("dir");
    let binary = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(binary.parent().expect("bin dir")).expect("dir");
    let binary_bytes = macho_dylib_with_uuid(BINARY_UUID).expect("fixture fits");
    std::fs::write(&binary, &binary_bytes).expect("binary written");
    let stripped_bytes = macho_object(b"stripped binary").expect("fixture fits");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[
                strip.display().to_string().as_str(),
                "-S",
                "build/bin/HelloApp",
            ],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/bin/HelloApp", stripped_bytes),
    ]));
    let journal =
        hbr_events::Journal::open(&root.join("cache"), &BuildId::parse("hm48").expect("id"))
            .expect("journal opens");
    let tool = StripTool::new(
        strip,
        root.clone(),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
    );
    let argv = build_strip_argv(
        Path::new("strip"),
        &StripRequest {
            binary: "build/bin/HelloApp".to_owned(),
            strip_style: StripStyle::Debugging,
        },
    )
    .expect("strip argv synthesizes");
    assert_eq!(
        argv,
        vec![
            "strip".to_owned(),
            "-S".to_owned(),
            "build/bin/HelloApp".to_owned()
        ],
        "the strip argv carries the STRIP_STYLE flag and the repo-relative binary"
    );
    run_strip(
        &tool,
        &StripRequest {
            binary: "build/bin/HelloApp".to_owned(),
            strip_style: StripStyle::Debugging,
        },
        &journal,
        &release,
    )
    .expect("strip runs");
    drop(tool);
    let events = close_and_parse(journal);
    for kind in ["action_start", "action_end"] {
        let event = events
            .iter()
            .find(|event| event["kind"] == kind && event["domain"] == "strip")
            .unwrap_or_else(|| panic!("the {kind} strip event is journalled: {events:?}"));
        assert_eq!(
            event["action_id"], "strip:HelloApp",
            "the strip action rides the strip action id"
        );
    }
    let evidence = events
        .iter()
        .find(|event| event["kind"] == "strip_settings")
        .expect("the settings-evidence event is journalled");
    assert_eq!(evidence["style"], "debugging");
    assert_eq!(evidence["configuration"], "Release");
    let _ = std::fs::remove_dir_all(&root);
}

/// Scope: "If the linker lacks a debug map (peregrine D3 history), typed
/// diagnostic and ld64 fallback" — a dSYM-needing build whose requested
/// backend is peregrine downgrades to ld64 with a typed `HBR-0721`
/// diagnostic naming the recorded upstream gap, and the register carries
/// the gap.
#[test]
fn dsym_backend_downgrades_peregrine_to_ld64_with_a_typed_diagnostic() {
    let (backend, diagnostic) = debug_map_backend(BackendConfig::Peregrine);
    assert_eq!(backend, BackendConfig::Ld64, "the fallback backend is ld64");
    let diagnostic = diagnostic.expect("the typed diagnostic rides the fallback");
    assert_eq!(diagnostic.diagnostic().code().to_string(), "HBR-0721");
    assert!(
        upstream_gaps().iter().any(|gap| gap.id == "pgr-debug-map"),
        "the debug-map gap is recorded in the upstream-gap register"
    );
    // ld64 needs no fallback; auto pins ld64 for dSYM builds in phase 1.
    let (ld, none) = debug_map_backend(BackendConfig::Ld64);
    assert_eq!(ld, BackendConfig::Ld64);
    assert!(none.is_none());
    let (auto, none) = debug_map_backend(BackendConfig::Auto);
    assert_eq!(auto, BackendConfig::Ld64, "auto pins ld64 for dSYM builds");
    assert!(none.is_none());
}
