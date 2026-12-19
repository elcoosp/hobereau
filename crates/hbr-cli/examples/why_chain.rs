//! The HM-109 runnable demo (the deliverable "runnable demo of the
//! capability; uses fakes on Linux"): the why II surface over a REAL
//! fixture build — the hbr-graph scheduler journals each executed
//! two-level action's typed key preimage right after its
//! `action_start` — replayed through the REAL `hobereau` argv surface:
//!
//! 1. two scheduler builds (the second edits the producer's input, so
//!    the dependent re-runs through the cutoff boundary);
//! 2. `hobereau why swiftc:app --json` — the reason chain plus the
//!    transitive `chain` (A1): the first changed input token with both
//!    digests;
//! 3. `hobereau why swiftc:app --not --json` — the why-not verdict;
//! 4. `hobereau cache doctor --json` — the cache-miss diagnosis (A2):
//!    the differing preimage field between the two recorded keys of the
//!    same action id;
//! 5. `hobereau diff-builds hm109-demo-a hm109-demo-b --json` — the
//!    added, removed and changed actions with reasons and durations (A3).
//!
//! Run it with:
//!
//! ```text
//! cargo run -p hbr-cli --example why_chain
//! ```
//!
//! The printed JSON documents are the real commands' final objects; the
//! fake tools keep the demo hermetic (zero real tool invocations).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_cas::{ActionKey, ArgToken, Digest, Domain, KeyBuilder, KeyPreimage};
use hbr_diag::Diagnostic;
use hbr_events::BuildId;
use hbr_exec::ToolDriver;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_fs::PathToken;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionInput, ActionKind, ActionOutput, CasCache,
    DiscoveryConfig, ExecCtx, OutputSlot, Scheduler, StateStore,
};

/// One two-level demo action: its preimage pins a source file's content
/// digest; its payload derives from that content (so an edit moves the
/// output digest and re-keys the dependent — the cutoff boundary).
struct DemoAction {
    id: ActionId,
    preimage: KeyPreimage,
    source: PathBuf,
    deps: Vec<ActionId>,
    output: &'static str,
}

impl DemoAction {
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
        let digest = Digest::of_file(&source).expect("the demo source is readable");
        let mut builder = KeyBuilder::new(domain)
            .toolchain_fingerprint("hm109-demo-toolchain")
            .sdk_fingerprint("hm109-demo-sdk")
            .arg(ArgToken::lit(tool))
            .arg(ArgToken::Path(PathToken::new(source_rel).expect("token")))
            .input(PathToken::new(source_rel).expect("token"), digest);
        for _dep in deps {
            // The declared output-slot dependency: the scheduler folds the
            // producer's settled slot-0 digest into the re-keyed preimage.
            builder = builder.arg(ArgToken::OutputSlot(0));
        }
        DemoAction {
            id: ActionId::new(id_text).expect("the id is valid"),
            preimage: builder.build(),
            source,
            deps: deps
                .iter()
                .map(|dep| ActionId::new(*dep).expect("the id is valid"))
                .collect(),
            output,
        }
    }
}

impl Action for DemoAction {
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
        vec![OutputSlot::new(0, self.output).expect("the slot is valid")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        // The payload derives from the input content, like a real
        // compile: the edit in build 2 moves the output digest, which
        // moves the dependent's re-keyed key.
        let content = std::fs::read(&self.source).unwrap_or_default();
        let mut payload = format!("{}: ", self.id).into_bytes();
        payload.extend_from_slice(&content);
        Ok(ActionOutput { payload })
    }
}

/// One scheduler build over the demo cache dir, exactly as the pipeline
/// wires it (the real journals, the real per-repo state).
fn run_build(
    cache_dir: &Path,
    root: &Path,
    driver: &Arc<dyn ToolDriver>,
    actions: Vec<DemoAction>,
    build_id: &str,
) {
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(Arc::new(action)).expect("the action is added");
    }
    let provider = Arc::new(
        CasCache::new(
            Arc::new(hbr_cas::CasStore::open(cache_dir).expect("the store opens")),
            hbr_cas::ActionCache::open(cache_dir).expect("the action cache opens"),
        )
        .with_discovery(cache_dir, DiscoveryConfig::new(root))
        .expect("discovery opens"),
    );
    let build = BuildId::parse(build_id).expect("the build id parses");
    let journal =
        Arc::new(hbr_events::Journal::open(cache_dir, &build).expect("the journal opens"));
    let state = StateStore::open(&root.join(".hobereau").join("state")).expect("the state opens");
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
    let runtime = tokio::runtime::Runtime::new().expect("the runtime builds");
    runtime
        .block_on(scheduler.run())
        .expect("the build completes");
    drop(journal);
}

/// Recursive copy of the fixture inputs into the scratch root.
fn copy_tree(source: &Path, destination: &Path) {
    for entry in walk_files(source) {
        let relative = entry
            .strip_prefix(source)
            .expect("every walked file sits under the source");
        let target = destination.join(relative);
        std::fs::create_dir_all(target.parent().expect("the parent exists"))
            .expect("the target dir is creatable");
        std::fs::copy(&entry, &target).expect("the file copy succeeds");
    }
}

/// Every file under `root`, sorted, as absolute paths.
fn walk_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("read_dir works")
            .filter_map(Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        for entry in entries {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

fn main() {
    // The fixture lives at the workspace root; the demo copies it into a
    // scratch root (never touching the real tree).
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/hello-macos");
    let scratch =
        std::env::temp_dir().join(format!("hbr-cli-example-why-chain-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("the scratch root is creatable");
    copy_tree(&fixture, &scratch);

    // The fake toolchain layout (the config probe reads it) plus the §5.4
    // script — the demo's scheduler builds never spawn a tool, but the
    // CLI's config stage probes the layout, so the fake answers exist.
    let developer_dir = scratch.join("fake-developer-dir");
    let usr_bin = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    std::fs::create_dir_all(&usr_bin).expect("the fake usr/bin is creatable");
    for (tool, body) in [
        ("swiftc", b"fake swiftc".as_slice()),
        ("clang", b"fake clang".as_slice()),
        ("ld", b"fake ld".as_slice()),
    ] {
        std::fs::write(usr_bin.join(tool), body).expect("the fake tool is writable");
    }
    let object = macho_object(b"why-chain demo object").expect("the fixture fits");
    let driver: Arc<dyn ToolDriver> = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            hbr_exec::ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates("build/HelloApp/Sources/HelloApp/Hello.o", object),
    ]));

    // Build 1 runs both demo actions; build 2 edits the producer's input
    // file (a real file of the fixture app), so `clang:lib` re-runs with
    // `input_changed` and `swiftc:app` re-runs through the cutoff
    // boundary with `dep_output_changed`.
    let cache_dir = scratch.join("cache");
    let source_rel = "Sources/HelloApp/Hello.swift";
    let actions = |root: &Path| {
        vec![
            DemoAction::new(
                "clang:lib",
                Domain::Clang,
                "clang",
                root,
                source_rel,
                &[],
                "build/lib.o",
            ),
            DemoAction::new(
                "swiftc:app",
                Domain::Swiftc,
                "swiftc",
                root,
                source_rel,
                &["clang:lib"],
                "build/app.o",
            ),
        ]
    };
    run_build(
        &cache_dir,
        &scratch,
        &driver,
        actions(&scratch),
        "hm109-demo-a",
    );
    let text =
        std::fs::read_to_string(scratch.join(source_rel)).expect("the fixture source is readable");
    std::fs::write(scratch.join(source_rel), format!("{text}\n// changed\n"))
        .expect("the source edit lands");
    run_build(
        &cache_dir,
        &scratch,
        &driver,
        actions(&scratch),
        "hm109-demo-b",
    );

    // The real argv surface over the demo layout: every document below is
    // the command's one final JSON object.
    let env = BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ]);
    let repo = scratch.display().to_string();
    let steps: [(&str, Vec<&str>); 4] = [
        (
            "hobereau why swiftc:app (the reason chain + the transitive chain, HM-109 A1)",
            vec!["why", "swiftc:app"],
        ),
        (
            "hobereau why swiftc:app --not (the why-not verdict, HM-109)",
            vec!["why", "swiftc:app", "--not"],
        ),
        (
            "hobereau cache doctor (the cache-miss diagnosis, HM-109 A2)",
            vec!["cache", "doctor"],
        ),
        (
            "hobereau diff-builds (added/removed/changed, HM-109 A3)",
            vec!["diff-builds", "hm109-demo-a", "hm109-demo-b"],
        ),
    ];
    for (heading, command) in steps {
        eprintln!("--- {heading} ---");
        let mut argv = vec!["hobereau"];
        argv.extend(command.iter().copied());
        argv.extend(["--repo", repo.as_str(), "--json"]);
        let code = hbr_cli::run_argv(&argv, Some(Arc::clone(&driver)), Some(&env)).unwrap_or_else(
            |error| {
                eprintln!("{}", error.diagnostic().message());
                error.exit_code()
            },
        );
        // diff-builds exits 1 on a difference (diff(1) semantics) — the
        // demo's builds DO differ, so exit 1 is its expected verdict.
        let expected = i32::from(command[0] == "diff-builds");
        if code != expected {
            eprintln!("the demo step failed with exit {code}");
            std::process::exit(code);
        }
    }
    let _ = std::fs::remove_dir_all(&scratch);
}
