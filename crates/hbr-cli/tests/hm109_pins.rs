//! HM-109 acceptance pins and scope suite (`milestones/HM-109.md`), the
//! pins quoted verbatim in the comments above their tests (A.12: every
//! pin quoted above its test). The pins run the REAL evidence pipeline —
//! the hbr-graph scheduler, the REAL journal format (ADR-0007), the REAL
//! per-repo state (`.hobereau/state`) and the REAL CLI surface
//! (`run_argv_with_output`) — with the §5.4 fake tools, so every command
//! is provable on Linux without Xcode.
//!
//! Plan pins:
//! - A1: "why names the first changed input token with old and new digests, transitively through cutoff boundaries (fixture graph)."
//! - A2: "Cache-miss diagnosis identifies the differing preimage field between consecutive keys of the same action id (golden)."
//! - A3: "diff-builds lists added, removed and changed actions with reasons and durations (golden from two recorded journals)."
//! - A4: "Absolute-path leakage in a key preimage is detected and reported with the argv index."

#![deny(missing_docs)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cas::{
    ActionCache, ActionKey, ArgToken, CasStore, Digest, Domain, KeyBuilder, KeyPreimage,
};
use hbr_diag::Diagnostic;
use hbr_events::BuildId;
use hbr_events::EventSink;
use hbr_exec::ToolDriver;
use hbr_fixtures::{GoldenMode, golden_check_pretty_json};
use hbr_fs::PathToken;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CasCache,
    DiscoveryConfig, ExecCtx, OutputSlot, Scheduler, StateStore,
};

/// The A.11 argv runner over a scratch root with the scripted fake tools:
/// every test drives the real surface (`run_argv_with_output`).
struct Cli<'a> {
    root: &'a Path,
    developer_dir: &'a Path,
    driver: Arc<dyn ToolDriver>,
}

impl Cli<'_> {
    /// Runs one argv (the subcommand plus arguments; the global flags
    /// `--repo`/`--json` are appended) and returns `(exit code, stdout,
    /// stderr)`.
    fn run(&self, command: &[&str]) -> (i32, Vec<u8>, Vec<u8>) {
        let repo = self.root.display().to_string();
        let env = dev_env(self.developer_dir, &self.root.join("cache"));
        let mut argv = vec!["hobereau"];
        argv.extend(command.iter().copied());
        argv.extend(["--repo", repo.as_str(), "--json"]);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = hbr_cli::run_argv_with_output(
            &argv,
            Some(Arc::clone(&self.driver)),
            Some(&env),
            &mut out,
            &mut err,
        )
        .expect("the argv parses");
        (code, out, err)
    }
}

/// The layered env the pipeline resolution reads: the fake developer dir
/// and the scratch cache dir.
fn dev_env(developer_dir: &Path, cache_dir: &Path) -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}

/// Parses the ONE final JSON object off a command's stdout.
fn one_object(out: &[u8], label: &str) -> serde_json::Value {
    let stdout = String::from_utf8(out.to_vec()).expect("stdout is utf-8");
    let objects: Vec<serde_json::Value> = stdout
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            serde_json::from_str(line)
                .unwrap_or_else(|error| panic!("{label} line is JSON: {error}"))
        })
        .collect();
    assert_eq!(
        objects.len(),
        1,
        "{label} emits exactly one JSON object: {stdout:?}"
    );
    objects[0].clone()
}

/// One two-level fixture action: its declared preimage pins a source
/// file's content digest, its payload derives from that file's content
/// (like a real compile, so an input edit moves the output digest), and
/// its declared dependencies re-key it from the producers' settled output
/// digests (HM-15 constructive traces) — the cutoff boundaries the A1
/// chain walks and the preimages the doctor folds.
struct FixtureAction {
    id: ActionId,
    preimage: KeyPreimage,
    source: std::path::PathBuf,
    deps: Vec<ActionId>,
    output: &'static str,
    runs: Arc<AtomicUsize>,
}

impl FixtureAction {
    fn new(
        id_text: &str,
        domain: Domain,
        tool: &str,
        root: &Path,
        source_rel: &str,
        deps: &[&str],
        output: &'static str,
    ) -> Self {
        let source = root.join(source_rel);
        let digest = Digest::of_file(&source).expect("fixture source readable");
        let mut builder = KeyBuilder::new(domain)
            .toolchain_fingerprint("hm109-toolchain")
            .sdk_fingerprint("hm109-sdk")
            .arg(ArgToken::lit(tool))
            .arg(ArgToken::Path(PathToken::new(source_rel).expect("token")))
            .input(PathToken::new(source_rel).expect("token"), digest);
        for _dep in deps {
            // The declared output-slot dependency: the scheduler folds the
            // producer's settled slot-0 digest into the re-keyed preimage.
            builder = builder.arg(ArgToken::OutputSlot(0));
        }
        FixtureAction {
            id: ActionId::new(id_text).expect("valid id"),
            preimage: builder.build(),
            source,
            deps: deps
                .iter()
                .map(|dep| ActionId::new(*dep).expect("id"))
                .collect(),
            output,
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Action for FixtureAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::Compile
    }

    fn key(&self) -> ActionKey {
        ActionKey::of(&self.preimage)
    }

    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.preimage.clone())
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn inputs(&self) -> Vec<ActionInput> {
        self.deps
            .iter()
            .map(|producer| ActionInput::Output {
                action: producer.clone(),
                slot: 0,
            })
            .collect()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        vec![OutputSlot::new(0, self.output).expect("slot")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        // The payload derives from the input file's content, like a real
        // compile: an input edit moves the output digest, which moves the
        // dependent's re-keyed key — the cutoff boundary the chain walks.
        let content = std::fs::read(&self.source).unwrap_or_else(|_| b"hm109 fixture".to_vec());
        let mut payload = format!("{}: ", self.id).into_bytes();
        payload.extend_from_slice(&content);
        Ok(ActionOutput { payload })
    }
}

/// One scheduler build over the REAL journal + state layout the CLI reads
/// (`<cache>/journals/<build-id>.ndjson`, `.hobereau/state/graph.v1`),
/// exactly as `pipeline::run_scheduler` wires them.
fn run_scheduler_build(
    cache_dir: &Path,
    root: &Path,
    driver: &Arc<dyn ToolDriver>,
    actions: Vec<Arc<dyn Action>>,
    build_id: &str,
) {
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(action).expect("added");
    }
    let provider = Arc::new(
        CasCache::new(
            Arc::new(CasStore::open(cache_dir).expect("store opens")),
            ActionCache::open(cache_dir).expect("action cache opens"),
        )
        .with_discovery(cache_dir, DiscoveryConfig::new(root))
        .expect("discovery opens"),
    );
    let build = BuildId::parse(build_id).expect("build id");
    let journal = Arc::new(hbr_events::Journal::open(cache_dir, &build).expect("journal opens"));
    let state = StateStore::open(&root.join(".hobereau").join("state")).expect("state opens");
    let scheduler = Scheduler::new(
        Arc::new(graph),
        provider,
        Arc::clone(&journal),
        2,
        build,
        cache_dir,
    )
    .with_state(state)
    .with_driver(Arc::clone(driver));
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime
        .block_on(scheduler.run())
        .expect("the build completes");
    // Drop the last journal Arc so the writer thread drains before the
    // CLI replays the files.
    drop(journal);
}

/// The fixture graph: the `clang:lib` producer over `src/lib.c` and the
/// `swiftc:app` dependent over `src/main.c`, wired through the producer's
/// output slot.
fn fixture_graph(root: &Path) -> Vec<Arc<dyn Action>> {
    vec![
        Arc::new(FixtureAction::new(
            "clang:lib",
            Domain::Clang,
            "clang",
            root,
            "src/lib.c",
            &[],
            "build/lib.o",
        )),
        Arc::new(FixtureAction::new(
            "swiftc:app",
            Domain::Swiftc,
            "swiftc",
            root,
            "src/main.c",
            &["clang:lib"],
            "build/app.o",
        )),
    ]
}

/// HM-109 A1: "why names the first changed input token with old and new digests, transitively through cutoff boundaries (fixture graph)."
///
/// The fixture graph is the REAL scheduler over two builds: build 1 runs
/// both actions (`first_build`); build 2 edits `src/lib.c`, so
/// `clang:lib` re-runs with `input_changed` (token + both digests) and
/// `swiftc:app` — whose OWN inputs are unchanged — re-rans through the
/// cutoff boundary with `dep_output_changed`. The chain must walk from
/// the queried dependent THROUGH the boundary to the producer's changed
/// input and name the token and BOTH digests.
#[test]
fn a1_why_names_the_first_changed_input_transitively_through_cutoff_boundaries() {
    let root = scratch("hm109-a1");
    let developer_dir = fake_developer_dir("hm109-a1-dev");
    install_demo_app(&root);
    std::fs::create_dir_all(root.join("src")).expect("src dir");
    std::fs::write(root.join("src/lib.c"), b"lib v1").expect("lib.c written");
    std::fs::write(root.join("src/main.c"), b"main v1").expect("main.c written");
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        fixture_graph(&root),
        "hm109-a1-b1",
    );
    let old_digest = Digest::of_file(&root.join("src/lib.c"))
        .expect("lib.c readable")
        .to_hex();

    // The rebuild: the producer's INPUT changes; the dependent's own
    // inputs do not, so its only rebuild reason rides the cutoff
    // boundary.
    std::fs::write(root.join("src/lib.c"), b"lib v2").expect("lib.c edited");
    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        fixture_graph(&root),
        "hm109-a1-b2",
    );
    let new_digest = Digest::of_file(&root.join("src/lib.c"))
        .expect("lib.c readable")
        .to_hex();
    assert_ne!(old_digest, new_digest, "the edit moved the digest");

    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let (code, out, err) = cli.run(&["why", "swiftc:app"]);
    assert_eq!(
        code,
        0,
        "why exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "why");
    assert_eq!(report["command"], "why");

    // The chain: from the queried dependent, through the dep-output
    // cutoff boundary, to the producer's changed input — the token and
    // BOTH digests named.
    let chain = &report["chain"];
    assert!(!chain.is_null(), "why reports the causal chain: {report}");
    assert_eq!(
        chain["first_changed_input"]["token"], "@repo/src/lib.c",
        "A1: the first changed input token is named through the boundary"
    );
    assert_eq!(
        chain["first_changed_input"]["old_digest"], old_digest,
        "A1: the old digest is named"
    );
    assert_eq!(
        chain["first_changed_input"]["new_digest"], new_digest,
        "A1: the new digest is named"
    );
    let path = chain["boundary_path"].as_array().expect("boundary path");
    let path: Vec<&str> = path.iter().filter_map(|v| v.as_str()).collect();
    assert_eq!(
        path,
        vec!["swiftc:app", "clang:lib"],
        "A1: the boundary path walks dependent to producer"
    );
    assert_eq!(chain["root_reason"], "input_changed", "A1: the root cause");

    // The direct query names its own changed input in the same shape.
    let (code, out, _err) = cli.run(&["why", "clang:lib"]);
    assert_eq!(code, 0, "why on the producer exits 0");
    let report = one_object(&out, "why-producer");
    let chain = &report["chain"];
    assert_eq!(chain["first_changed_input"]["token"], "@repo/src/lib.c");
    assert_eq!(chain["boundary_path"][0], "clang:lib");
}

/// HM-109 scope "why-not": the inverse question — why did this NOT
/// rebuild. After the unchanged second build the action's latest verdict
/// is a cache hit, so `why --not` answers `cached` with the serving tier;
/// an executed action answers `ran` with its recorded reason; an
/// unmatched query answers honestly that no evidence matches (never a
/// fabricated reason).
#[test]
fn why_not_answers_the_cached_verdict_with_tier_and_the_ran_reason() {
    let root = scratch("hm109-whynot");
    let developer_dir = fake_developer_dir("hm109-whynot-dev");
    install_demo_app(&root);
    std::fs::create_dir_all(root.join("src")).expect("src dir");
    std::fs::write(root.join("src/lib.c"), b"lib v1").expect("lib.c written");
    std::fs::write(root.join("src/main.c"), b"main v1").expect("main.c written");
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    // Build 1 runs both; build 2 changes nothing (both cached).
    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        fixture_graph(&root),
        "hm109-wn-b1",
    );
    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        fixture_graph(&root),
        "hm109-wn-b2",
    );

    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };

    // Cached: the latest verdict is a cache hit; the answer names the
    // verdict and the tier that served it.
    let (code, out, err) = cli.run(&["why", "swiftc:app", "--not"]);
    assert_eq!(
        code,
        0,
        "why --not exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "why-not");
    assert_eq!(report["command"], "why");
    assert_eq!(report["not"], true);
    let actions = report["actions"].as_array().expect("actions");
    let node = actions
        .iter()
        .find(|node| node["action"] == "swiftc:app")
        .expect("the queried action is listed");
    assert_eq!(node["verdict"], "cached", "why-not: the cached verdict");
    assert!(
        !node["tier"].is_null(),
        "why-not names the serving tier: {node}"
    );

    // An executed action answers `ran` with its recorded reason. The
    // shared store's latest evidence for both actions is a cache hit, so
    // the ran verdict rides a single-build store: the only build
    // executed the action, and the answer names the reason.
    let root_one = scratch("hm109-whynot-ran");
    install_demo_app(&root_one);
    std::fs::create_dir_all(root_one.join("src")).expect("src dir");
    std::fs::write(root_one.join("src/lib.c"), b"lib v1").expect("lib.c");
    std::fs::write(root_one.join("src/main.c"), b"main v1").expect("main.c");
    run_scheduler_build(
        &root_one.join("cache"),
        &root_one,
        &driver,
        fixture_graph(&root_one),
        "hm109-wn-b3",
    );
    let cli_one = Cli {
        root: &root_one,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let (code, out, _err) = cli_one.run(&["why", "swiftc:app", "--not"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "why-not-ran");
    let node = report["actions"]
        .as_array()
        .expect("actions")
        .iter()
        .find(|node| node["action"] == "swiftc:app")
        .expect("the dependent is listed");
    assert_eq!(
        node["verdict"], "ran",
        "the only build executed it: why-not answers ran"
    );
    assert_eq!(
        node["reason"]["kind"], "first_build",
        "the reason rides the ran verdict"
    );

    // An unmatched query answers honestly: no evidence, no fabricated
    // reason.
    let (code, out, _err) = cli.run(&["why", "no-such-thing", "--not"]);
    assert_eq!(
        code, 0,
        "why --not over an unmatched query still answers (the answer is: absent)"
    );
    let report = one_object(&out, "why-not-absent");
    assert_eq!(report["matched"], false, "the unmatched query is honest");
    assert!(
        report["actions"].as_array().expect("actions").is_empty(),
        "no fabricated actions"
    );
}

/// The two-build fixture the A2/A3 recordings replay: build A runs
/// `clang:lib`, `clang:extra` and the dependent `swiftc:app`; build B
/// edits `src/lib.c` (so `clang:lib` re-keys and re-runs), deletes
/// `src/extra.c` (so `clang:extra` vanishes from the plan) and adds the
/// `scan:app` action — the added/removed/changed trio A3 pins.
fn fixture_roots(root: &Path) {
    std::fs::create_dir_all(root.join("src")).expect("src dir");
    std::fs::write(root.join("src/lib.c"), b"lib v1").expect("lib.c written");
    std::fs::write(root.join("src/extra.c"), b"extra v1").expect("extra.c written");
    std::fs::write(root.join("src/main.c"), b"main v1").expect("main.c written");
}

fn build_a_graph(root: &Path) -> Vec<Arc<dyn Action>> {
    vec![
        Arc::new(FixtureAction::new(
            "clang:lib",
            Domain::Clang,
            "clang",
            root,
            "src/lib.c",
            &[],
            "build/lib.o",
        )),
        Arc::new(FixtureAction::new(
            "clang:extra",
            Domain::Clang,
            "clang",
            root,
            "src/extra.c",
            &[],
            "build/extra.o",
        )),
        Arc::new(FixtureAction::new(
            "swiftc:app",
            Domain::Swiftc,
            "swiftc",
            root,
            "src/main.c",
            &["clang:lib", "clang:extra"],
            "build/app.o",
        )),
    ]
}

fn build_b_graph(root: &Path) -> Vec<Arc<dyn Action>> {
    vec![
        Arc::new(FixtureAction::new(
            "clang:lib",
            Domain::Clang,
            "clang",
            root,
            "src/lib.c",
            &[],
            "build/lib.o",
        )),
        Arc::new(FixtureAction::new(
            "swiftc:app",
            Domain::Swiftc,
            "swiftc",
            root,
            "src/main.c",
            &["clang:lib"],
            "build/app.o",
        )),
        Arc::new(FixtureAction::new(
            "scan:app",
            Domain::Scan,
            "swift-frontend",
            root,
            "src/main.c",
            &[],
            "build/app.scan",
        )),
    ]
}

/// HM-109 A2: "Cache-miss diagnosis identifies the differing preimage field between consecutive keys of the same action id (golden)."
///
/// Two REAL builds through the REAL scheduler (which journals each
/// executed two-level action's typed preimage right after its
/// `action_start`), then the REAL `cache doctor` over the recorded
/// journals: `clang:lib` ran in both builds with keys that differ — the
/// doctor names the differing preimage field through the REAL
/// `KeyPreimage::explain_diff` (the recorded renderings reconstruct to
/// their keys, fail-closed otherwise). The golden pins the diagnosis
/// document.
#[test]
fn a2_cache_miss_doctor_names_the_differing_preimage_field() {
    let root = scratch("hm109-a2");
    let developer_dir = fake_developer_dir("hm109-a2-dev");
    install_demo_app(&root);
    fixture_roots(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    run_scheduler_build(&cache_dir, &root, &driver, build_a_graph(&root), "hm109-a");
    std::fs::write(root.join("src/lib.c"), b"lib v2").expect("lib.c edited");
    let _ = std::fs::remove_file(root.join("src/extra.c"));
    run_scheduler_build(&cache_dir, &root, &driver, build_b_graph(&root), "hm109-b");

    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let (code, out, err) = cli.run(&["cache", "doctor"]);
    assert_eq!(
        code,
        0,
        "cache doctor exits 0 over a clean store (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "cache doctor");
    assert_eq!(report["command"], "cache");
    assert_eq!(report["subcommand"], "doctor");

    // The diagnosis: clang:lib ran in both builds, its key moved, and the
    // doctor names the differing preimage field (the input digest).
    let diffs = report["diffs"].as_array().expect("diffs");
    let lib_diff = diffs
        .iter()
        .find(|diff| diff["action"] == "clang:lib")
        .expect("clang:lib has consecutive keys that differ");
    assert_eq!(
        lib_diff["field"], "inputs[@repo/src/lib.c]",
        "A2: the differing preimage field is named: {lib_diff}"
    );
    assert_ne!(lib_diff["from_key"], lib_diff["to_key"], "the keys differ");
    // The dependent's key moved too (its folded dep output moved).
    assert!(
        diffs.iter().any(|diff| diff["action"] == "swiftc:app"),
        "the dependent's consecutive keys are diagnosed: {diffs:?}"
    );
    // No leakage in real builds: the honest negative scan.
    assert_eq!(
        report["leaks"].as_array().expect("leaks").len(),
        0,
        "real preimages carry no absolute paths"
    );
    assert_eq!(report["clean"], true);

    golden_check_pretty_json(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm109_cache_doctor_v1.json"),
        &report,
        GoldenMode::from_env(),
    )
    .expect("the cache-doctor golden matches");
}

/// HM-109 A4: "Absolute-path leakage in a key preimage is detected and reported with the argv index."
///
/// The leaky journal is written through the REAL journal writer: the
/// producer here is the pre-HM-09 shape the doctor exists to catch — its
/// preimage (built through the real `KeyBuilder`, whose `Lit` elements
/// are free text) carries an absolute worktree path at argv[1]. The doctor
/// reconstructs the rendering (its key round-trips), scans it and reports
/// `HBR-0920` naming the argv index; the real-build journals scanned in
/// the same run carry zero leaks (the honest negative half).
#[test]
fn a4_absolute_path_leakage_detected_and_reported_with_the_argv_index() {
    let root = scratch("hm109-a4");
    let developer_dir = fake_developer_dir("hm109-a4-dev");
    install_demo_app(&root);
    fixture_roots(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    // The honest builds first (zero leaks expected over them).
    run_scheduler_build(&cache_dir, &root, &driver, build_a_graph(&root), "hm109-a");

    // The leaky producer's journal: the real Journal writer, the real
    // preimage shape, one Lit element carrying an absolute path (the
    // KeyRewriter would refuse it; a buggy producer bypassed it).
    let digest = Digest::of_file(&root.join("src/lib.c")).expect("lib.c readable");
    let leaky = KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("hm109-toolchain")
        .sdk_fingerprint("hm109-sdk")
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::lit("/Users/alice/worktree/Sources/Secret.swift"))
        .input(PathToken::new("src/lib.c").expect("token"), digest)
        .build();
    let build = BuildId::parse("hm109-leak").expect("build id");
    let journal = hbr_events::Journal::open(&cache_dir, &build).expect("journal opens");
    journal.emit(hbr_events::Event::KeyPreimage {
        action_id: "clang:leaky".to_owned(),
        key: leaky.key().to_string(),
        preimage: leaky.explain().value().clone(),
    });
    drop(journal);

    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let (code, out, err) = cli.run(&["cache", "doctor"]);
    assert_eq!(
        code,
        1,
        "the doctor exits 1 when a preimage leaks (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "cache doctor leaky");
    let findings = report["leaks"].as_array().expect("leaks");
    assert_eq!(findings.len(), 1, "exactly the leaky preimage: {report}");
    let leak = &findings[0];
    assert_eq!(leak["action"], "clang:leaky");
    assert_eq!(leak["code"], "HBR-0920", "the finding is typed");
    assert_eq!(
        leak["field"], "argv[1]",
        "A4: the argv index is named: {leak}"
    );
    assert_eq!(
        leak["path"], "/Users/alice/worktree/Sources/Secret.swift",
        "A4: the leaked path is named"
    );
    assert_eq!(report["clean"], false);
}

/// The fixture journal recorder (HM-109 A3 provenance): one `--ignored`
/// run builds the fixture graph twice through the REAL scheduler and
/// copies the recorded journals verbatim into `tests/fixtures/` —
/// recorded 2026-12-17 from the hbr-graph scheduler over the §5.4 fake
/// tools, journal schema v1. Re-record with
/// `cargo test -p hbr-cli --test hm109_pins -- --ignored record_fixture_journals`.
#[test]
#[ignore = "writes the checked-in fixture journals; run explicitly to re-record"]
fn record_fixture_journals() {
    let root = scratch("hm109-record");
    let developer_dir = fake_developer_dir("hm109-record-dev");
    install_demo_app(&root);
    fixture_roots(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;

    run_scheduler_build(&cache_dir, &root, &driver, build_a_graph(&root), "hm109-a");
    std::fs::write(root.join("src/lib.c"), b"lib v2").expect("lib.c edited");
    let _ = std::fs::remove_file(root.join("src/extra.c"));
    run_scheduler_build(&cache_dir, &root, &driver, build_b_graph(&root), "hm109-b");

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    std::fs::create_dir_all(&fixtures).expect("fixtures dir");
    for build_id in ["hm109-a", "hm109-b"] {
        let recorded = std::fs::read(
            cache_dir
                .join("journals")
                .join(format!("{build_id}.ndjson")),
        )
        .expect("the recorded journal reads");
        std::fs::write(fixtures.join(format!("{build_id}_v1.ndjson")), recorded)
            .expect("the fixture journal is written");
    }
}

/// HM-109 A3: "diff-builds lists added, removed and changed actions with reasons and durations (golden from two recorded journals)."
///
/// The two recorded journals are the checked-in fixture recordings of the
/// REAL scheduler builds (see `record_fixture_journals` for the
/// provenance and the recorder). The REAL `hobereau diff-builds` replays
/// them and lists the added (`scan:app`), removed (`clang:extra`) and
/// changed (`clang:lib`, `swiftc:app`) actions with their reasons and
/// recorded durations; the golden pins the report.
#[test]
fn a3_diff_builds_lists_added_removed_and_changed_actions() {
    let root = scratch("hm109-a3");
    let developer_dir = fake_developer_dir("hm109-a3-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));

    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    // The journals live in the cache dir the test lays out from the
    // checked-in fixture recordings.
    let cache_dir = root.join("cache").join("journals");
    std::fs::create_dir_all(&cache_dir).expect("journals dir");
    for build_id in ["hm109-a", "hm109-b"] {
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(format!("tests/fixtures/{build_id}_v1.ndjson"));
        let recorded = std::fs::read(&fixture).expect("the fixture journal reads");
        std::fs::write(cache_dir.join(format!("{build_id}.ndjson")), recorded)
            .expect("the journal is staged");
    }

    let (code, out, err) = cli.run(&["diff-builds", "hm109-a", "hm109-b"]);
    assert_eq!(
        code,
        1,
        "diff-builds exits 1 when the builds differ (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff-builds");
    assert_eq!(report["command"], "diff-builds");
    assert_eq!(report["a"], "hm109-a");
    assert_eq!(report["b"], "hm109-b");
    assert_eq!(report["identical"], false);

    let added = report["added"].as_array().expect("added");
    assert_eq!(added.len(), 1, "scan:app was added: {report}");
    assert_eq!(added[0]["action"], "scan:app");
    assert_eq!(added[0]["reason"]["kind"], "first_build");
    assert!(
        added[0]["dur_ms"].is_u64(),
        "the duration rides the added action"
    );

    let removed = report["removed"].as_array().expect("removed");
    assert_eq!(removed.len(), 1, "clang:extra was removed: {report}");
    assert_eq!(removed[0]["action"], "clang:extra");
    assert!(
        removed[0]["dur_ms"].is_u64(),
        "the duration rides the removed action"
    );

    let changed = report["changed"].as_array().expect("changed");
    let actions: Vec<&str> = changed
        .iter()
        .filter_map(|node| node["action"].as_str())
        .collect();
    assert_eq!(
        actions,
        vec!["clang:lib", "swiftc:app"],
        "the two re-keyed actions changed"
    );
    let lib = changed
        .iter()
        .find(|node| node["action"] == "clang:lib")
        .expect("lib");
    assert_ne!(lib["key_a"], lib["key_b"], "the key moved");
    assert_eq!(
        lib["reason"]["kind"], "input_changed",
        "the changed action carries its reason"
    );
    assert!(
        lib["dur_ms_a"].is_u64() && lib["dur_ms_b"].is_u64(),
        "both durations ride the changed action"
    );

    golden_check_pretty_json(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm109_diff_builds_v1.json"),
        &report,
        GoldenMode::from_env(),
    )
    .expect("the diff-builds golden matches");
}
