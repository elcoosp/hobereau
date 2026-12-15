//! The HM-92 runnable demo: parse a recorded swift-testing JSON event
//! stream into the events model (discovery via the manifest records,
//! case starts/ends as action events, the failing issue as the
//! registered diagnostic, the skip as the journal extension), shard the
//! discovered set deterministically, select the affected targets over a
//! small build graph and replay a fail-then-pass retry through the
//! sanctioned `ToolDriver` seam — the full HM-92 lane, end to end, on
//! every host (the runner itself is the scripted fake; the real
//! `swift test` spawn is the macOS lane's delegation, the T2 contract
//! is the argv planning and the stream reading).

use std::collections::BTreeMap;
use std::sync::Mutex;

use hbr_cas::{ActionKey, ArgToken, Domain, KeyBuilder};
use hbr_diag::{Code, Diagnostic};
use hbr_events::Event;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
use hbr_fs::PathToken;
use hbr_graph::{ActionGraph, ActionId, ActionKind, ActionOutput, ExecCtx, OutputSlot};
use hbr_test::{
    AffectedTarget, DiscoveredTest, RetryPolicy, RunSpec, ShardPlan, TestLane, TestOutcome,
    discover_tests, events_from_stream, parse_stream, run_tests_with_retry, select_affected,
    shard_argv, swift_test_key, time_limit_events,
};

/// The recorded stream (see `fixtures/test/provenance.md` for the
/// field-by-field sources).
const RECORDED: &str = include_str!("../../../fixtures/test/swift-testing-stream.jsonl");

fn a1_lane() {
    println!("== A1: the swift-testing event stream parses into the events model");
    let records = parse_stream(RECORDED).expect("the recorded stream reads");
    let discovered: Vec<DiscoveredTest> = discover_tests(&records);
    println!(
        "   discovery via list: {} manifest records",
        discovered.len()
    );
    for test in &discovered {
        let location = test.source_location.as_ref().map_or_else(
            || "<unknown>".to_owned(),
            hbr_test::SourceLocation::position,
        );
        println!("   - {} at {location}", test.name);
    }

    let events = events_from_stream(&records);
    let mut census: BTreeMap<&str, usize> = BTreeMap::new();
    for event in &events {
        *census.entry(event.kind()).or_default() += 1;
    }
    println!("   mapped events (the journal's kinds):");
    for (kind, count) in &census {
        println!("   - {kind}: {count}");
    }
    println!(
        "   the case key is content-derived: {}",
        swift_test_key(&discovered[0].id)
    );
}

fn a2_lane(discovered: &[DiscoveredTest]) {
    println!("== A2: deterministic sharding (content hash buckets)");
    let ids: Vec<String> = discovered.iter().map(|test| test.id.clone()).collect();
    for shard in 0..2u32 {
        let plan = ShardPlan::new(shard, 2).expect("the plan validates");
        let selected = plan.select(ids.iter().map(String::as_str));
        println!("   shard {shard} of 2: {} ids", selected.len());
    }
    let plan = ShardPlan::new(1, 2).expect("the plan validates");
    let argv = shard_argv(&plan, &ids, "CartTests").expect("the selection forms");
    println!("   shard 1's delegation argv: {argv:?}");
}

/// A minimal build action declaring file inputs and deps (the shape the
/// affected walk reads; the real `Action` trait).
struct DeclaredAction {
    id: ActionId,
    key: ActionKey,
    deps: Vec<ActionId>,
    files: Vec<PathToken>,
}

impl DeclaredAction {
    fn new(id: &str, deps: &[&str], files: &[&str]) -> Self {
        let preimage = KeyBuilder::new(Domain::Module)
            .toolchain_fingerprint("swift-testing-demo")
            .sdk_fingerprint("swift-testing-demo")
            .arg(ArgToken::lit("declared"))
            .arg(ArgToken::lit(format!("@repo/{id}")))
            .build();
        Self {
            id: ActionId::new(id).expect("the id is non-empty"),
            key: ActionKey::of(&preimage),
            deps: deps
                .iter()
                .map(|dep| ActionId::new(*dep).expect("the dep id"))
                .collect(),
            files: files
                .iter()
                .map(|file| PathToken::new(file).expect("the token is repo-relative"))
                .collect(),
        }
    }
}

impl hbr_graph::Action for DeclaredAction {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::custom("test-build")
    }

    fn key(&self) -> ActionKey {
        self.key.clone()
    }

    fn deps(&self) -> &[ActionId] {
        &self.deps
    }

    fn inputs(&self) -> Vec<hbr_graph::ActionInput> {
        self.files
            .iter()
            .cloned()
            .map(hbr_graph::ActionInput::File)
            .collect()
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        Vec::new()
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        Ok(ActionOutput {
            payload: b"declared".to_vec(),
        })
    }
}

fn a3_lane() {
    println!("== A3: --affected over the real build graph");
    let mut graph = ActionGraph::new();
    for action in [
        DeclaredAction::new("compile:S1", &[], &["Sources/App/S1.swift"]),
        DeclaredAction::new("module:a", &["compile:S1"], &[]),
        DeclaredAction::new("bundle:test", &["module:a"], &[]),
        DeclaredAction::new("compile:other", &[], &["Sources/Other/N1.swift"]),
    ] {
        graph
            .add(std::sync::Arc::new(action))
            .expect("the DAG validates");
    }
    let targets = vec![
        AffectedTarget::new(
            "CartTests",
            vec![ActionId::new("bundle:test").expect("the id")],
        )
        .expect("the target validates"),
    ];
    let changed = vec![PathToken::new("Sources/App/S1.swift").expect("the token")];
    let selected = select_affected(&graph, &changed, &targets).expect("the walk reads");
    println!("   changed Sources/App/S1.swift -> affected: {selected:?}");
}

/// The attempt-sequenced fake: one recorded response per invocation,
/// in call order (the fail-then-pass replay).
struct SequenceDriver {
    responses: Mutex<Vec<ToolResponse>>,
}

impl ToolDriver for SequenceDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let mut responses = self.responses.lock().expect("the script lock");
        if responses.is_empty() {
            return Err(Diagnostic::new(
                Code::new(301),
                "the script is exhausted".to_owned(),
                "record one response per attempt",
            ));
        }
        Ok(responses.remove(0))
    }
}

/// The result lines one attempt prints (the documented `Test Case` set).
fn attempt(failed: bool) -> ToolResponse {
    let mut stdout = String::new();
    stdout.push_str("Test Case '-[CartTests.CartTotalTests totalWithTax]' started\n");
    stdout
        .push_str("Test Case '-[CartTests.CartTotalTests totalWithTax]' passed (0.01 seconds).\n");
    stdout.push_str("Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' started\n");
    if failed {
        stdout.push_str(
            "CartTotalTests.swift:19: error: -[CartTests.CartTotalTests totalWithEmptyCart] : Expectation failed: (total → 0) == (expected → 1999)\n",
        );
        stdout.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' failed (0.001 seconds).\n",
        );
    } else {
        stdout.push_str(
            "Test Case '-[CartTests.CartTotalTests totalWithEmptyCart]' passed (0.001 seconds).\n",
        );
    }
    ToolResponse::plain(i32::from(failed), stdout, "")
}

fn a4_lane() {
    println!("== A4: retry-and-flag-flaky over the delegation seam");
    let driver = SequenceDriver {
        responses: Mutex::new(vec![attempt(true), attempt(false)]),
    };
    let spec = RunSpec {
        lane: TestLane::MacosXctest {
            bundle: std::path::PathBuf::from("Products/UnitTests.xctest"),
        },
        cwd: std::path::PathBuf::from("."),
    };
    let report = run_tests_with_retry(
        &driver,
        &spec,
        &hbr_test::Selection::default(),
        "CartTests",
        RetryPolicy::new(2).expect("the policy validates"),
        &hbr_test::NullSink,
    )
    .expect("the retry run reads");
    for case in &report.cases {
        println!(
            "   {} -> {} ({} attempt(s) preserved)",
            case.identifier,
            case.verdict.as_str(),
            case.attempts.len()
        );
    }
    assert_eq!(report.flaky().len(), 1, "the rescued case is flaky");
    assert!(report.all_passed(), "the rescue landed");
    println!("   both attempts preserved: attempt one's failure output rides the report");
}

fn main() {
    a1_lane();
    let records = parse_stream(RECORDED).expect("the recorded stream reads");
    let discovered = discover_tests(&records);
    a2_lane(&discovered);
    a3_lane();
    a4_lane();

    // The time-limit observation (the scope's "time limits" line): the
    // budgeted manifest record replayed against a run that overran it.
    let budgeted = &discovered[3];
    let report = hbr_test::TestRunReport {
        cases: vec![hbr_test::TestCaseOutcome {
            identifier: budgeted.id.clone(),
            outcome: TestOutcome::Passed,
            dur_ms: 70_000,
            failure: None,
        }],
        exit: 0,
    };
    for event in time_limit_events(&discovered, &report) {
        let Event::Diagnostic { code, message, .. } = event else {
            continue;
        };
        println!("== time limits: {code}: {message}");
    }
    println!("== done (every lane replayed the recorded shapes)");
}
