//! HM-48 demo (milestones/HM-48.md): the dSYM and strip pipeline —
//! the dsymutil action with the object prefix map (one
//! `--object-prefix-map <old=new>` pair per checkout-root path) and the
//! probed `--linker=parallel` capability, the `object`-crate UUID parity
//! check between the binary's and the dwarf's `LC_UUID` load commands
//! (A1), the checkout-root leak scan over the produced dwarf bytes (A2),
//! the cached dSYM consult: a miss runs dsymutil and stores, the
//! identical consult hits and replays from the store with the source
//! binary absent (A3), the settings-driven strip policy with the
//! journaled strip action (A4), and the debug-map backend policy: a
//! dSYM build downgrades peregrine to ld64 with the typed `HBR-0721`
//! diagnostic (the D3 upstream gap).
//!
//! Run with: `cargo run -p hbr-link --example dsym_plan`

use std::path::Path;
use std::path::PathBuf;
use std::sync::Arc;

use hbr_events::{BuildId, Journal};
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, FixtureSet, ScriptStep, macho_dylib_with_uuid, macho_object};
use hbr_link::{
    DsymKeyConfig, DsymRequest, DsymutilTool, StripDecision, StripPlan, StripRequest, StripStyle,
    StripTool, debug_map_backend, dsym_cached, run_dsym, run_strip, strip_decision,
};

/// The binary UUID the demo's link emitted (real `LC_UUID` payload).
const BINARY_UUID: [u8; 16] = [
    0x48, 0x4d, 0x34, 0x38, 0xde, 0xad, 0xbe, 0xef, 0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77,
];

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-link-dsym-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root");

    // The linked binary (a real Mach-O with an LC_UUID) on disk; the
    // scripted dsymutil step produces the dwarf at the real bundle
    // layout with the SAME UUID, and the strip step strips in place.
    let binary_bytes = macho_dylib_with_uuid(BINARY_UUID).expect("binary fixture fits");
    let binary_path = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(binary_path.parent().expect("bin dir")).expect("bin dir");
    std::fs::write(&binary_path, &binary_bytes).expect("binary written");
    let dsymutil = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/dsymutil");
    let strip = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/strip");
    std::fs::create_dir_all(dsymutil.parent().expect("dir")).expect("dir");
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &[dsymutil.display().to_string().as_str()],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/HelloApp.dSYM/Contents/Resources/HelloApp.dwarf",
            macho_dylib_with_uuid(BINARY_UUID).expect("dwarf fixture fits"),
        )
        .creates(
            "build/HelloApp.dSYM/Contents/Info.plist",
            b"<?xml version=\"1.0\"?><plist version=\"1.0\"><dict/></plist>\n".to_vec(),
        ),
        ScriptStep::new(
            &[
                strip.display().to_string().as_str(),
                "-S",
                "build/bin/HelloApp",
            ],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(
            "build/bin/HelloApp",
            macho_object(b"stripped").expect("fits"),
        ),
    ]));
    let journal = Journal::open(&root.join("cache"), &BuildId::parse("demo").expect("id"))
        .expect("journal opens");
    let fx = FixtureSet::build().expect("fixtures build");
    let tool = DsymutilTool::new(
        dsymutil,
        root.clone(),
        Arc::clone(&driver) as Arc<dyn ToolDriver>,
    );
    let request = DsymRequest {
        binary: "build/bin/HelloApp".to_owned(),
        binary_digest: blake3::hash(&binary_bytes).to_hex().to_string(),
        output: "build/HelloApp.dSYM".to_owned(),
        objects: vec![(
            "build/obj/main.o".to_owned(),
            blake3::hash(b"object bytes").to_hex().to_string(),
        )],
        prefix_map: vec![(root.display().to_string(), "/remapped/toolchain".to_owned())],
        parallel_linker: true,
    };

    run_dsym_demo(&tool, &request, &journal, &fx);
    run_cache_demo(&root, &tool, &request, &journal, &fx);
    run_strip_demo(&root, strip, &driver, journal);

    let _ = std::fs::remove_dir_all(&root);
}

/// The A1+A2 demo: the dsymutil action with the reproducibility request
/// — the UUID parity check and the checkout-root leak scan pass.
fn run_dsym_demo(tool: &DsymutilTool, request: &DsymRequest, journal: &Journal, fx: &FixtureSet) {
    let output = run_dsym(tool, request, journal, fx).expect("dSYM verifies");
    println!(
        "A1+A2 dSYM: {} (dwarf digest {}…, UUID parity + no checkout-root leak)",
        output.dsym_dir.display(),
        &output.digest[..12]
    );
}

/// The A3 demo: the cached consult — a miss stores, the re-consult
/// (source binary deleted) hits and replays from the store.
fn run_cache_demo(
    root: &Path,
    tool: &DsymutilTool,
    request: &DsymRequest,
    journal: &Journal,
    fx: &FixtureSet,
) {
    let cache_dir = root.join("cache/cas");
    let store = hbr_cas::CasStore::open(&cache_dir).expect("store opens");
    let cache = hbr_cas::ActionCache::open(&cache_dir).expect("cache opens");
    let key_config = DsymKeyConfig {
        root: root.to_path_buf(),
        toolchain_fingerprint: "demo-toolchain".to_owned(),
        sdk_fingerprint: String::new(),
    };
    let first = dsym_cached(tool, request, &key_config, &cache, &store, journal, fx)
        .expect("first consult");
    let _ = std::fs::remove_dir_all(root.join("build/bin"));
    let second = dsym_cached(tool, request, &key_config, &cache, &store, journal, fx)
        .expect("second consult");
    println!(
        "A3 cache: first miss={} second hit={} digests match={}",
        !first.hit,
        second.hit,
        second.output.digest == first.output.digest
    );
}

/// The A4 demo: the strip policy consult and the journaled strip action,
/// the debug-map backend policy, the zero-tool guarantee and the journal
/// evidence.
fn run_strip_demo(root: &Path, strip: PathBuf, driver: &Arc<FakeDriver>, journal: Journal) {
    let plan = StripPlan {
        strip_installed_product: true,
        deployment_postprocessing: true,
        strip_style: StripStyle::Debugging,
        configuration: "Release".to_owned(),
    };
    match strip_decision(&plan) {
        StripDecision::Strip => {
            let strip_tool = StripTool::new(
                strip,
                root.to_path_buf(),
                Arc::clone(driver) as Arc<dyn ToolDriver>,
            );
            run_strip(
                &strip_tool,
                &StripRequest {
                    binary: "build/bin/HelloApp".to_owned(),
                    strip_style: StripStyle::Debugging,
                },
                &journal,
                &plan,
            )
            .expect("strip runs");
            println!("A4 strip: Release plan strips with -S and journals the action");
        }
        StripDecision::Skip { reason } => {
            println!("A4 strip: skipped — {reason}");
        }
    }

    // The debug-map backend policy: peregrine downgrades to ld64.
    let (backend, diagnostic) = debug_map_backend(hbr_link::BackendConfig::Peregrine);
    println!(
        "debug-map policy: Peregrine -> {backend:?} with {}",
        diagnostic.map_or_else(
            || "no diagnostic".to_owned(),
            |d| d.diagnostic().code().to_string(),
        )
    );

    // The zero-tool guarantee and the journal evidence.
    println!(
        "Zero-tool guarantee: {} tool invocations across dSYM and strip actions",
        driver.invocations().len()
    );
    let path = journal.path().to_path_buf();
    journal.close().expect("journal drains");
    let text = std::fs::read_to_string(path).unwrap_or_default();
    for kind in ["action_start", "action_end", "strip_settings"] {
        let count = text
            .lines()
            .filter(|line| line.contains(&format!("\"kind\":\"{kind}\"")))
            .count();
        println!("journal: {count} {kind} event(s)");
    }
}
