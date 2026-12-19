//! The HM-52 acceptance pins, each quoted verbatim from
//! `milestones/HM-52.md` above the test that encodes it. T1 (pure
//! logic) and T2 (FakeDriver/goldens) only; the real `sandbox-exec`
//! enforcement face is macOS CI (ADR-0021 §3), `#[ignore]`d here.

use std::collections::BTreeMap;

use hbr_cas::{ActionCache, CasStore};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_model::ScriptPhase;
use hbr_trust::{
    SandboxPolicy, ScriptExecution, ScriptSpec, TrustMode, TrustStore, decide_phase, run_declared,
    scan_stderr, violation_detail,
};

fn scratch(label: &str) -> std::path::PathBuf {
    static SEQ: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "hbr-trust-hm52-{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("creates the scratch dir");
    dir
}

fn phase(name: &str, script: &str) -> ScriptPhase {
    ScriptPhase {
        name: Some(name.to_owned()),
        shell_script: script.to_owned(),
        input_paths: vec![],
        output_paths: vec![],
        input_file_lists: None,
        output_file_lists: None,
        run_only_for_deployment_postprocessing: false,
        always_out_of_date: false,
        trusted: false,
    }
}

// Helper for the A1 default: the resolved `scripts.mode` when only the
// defaults layer is pushed.
fn resolved_default_scripts_mode() -> Option<String> {
    let mut config = hbr_model::LayeredConfig::new();
    config.push_defaults_layer();
    let resolution = config.resolve().ok()?;
    resolution
        .effective
        .get("scripts.mode")
        .map(|entry| entry.value.to_string())
}

// HM-52 A1: "Script phases are denied by default with a diagnostic naming
// the phase and the setting that enables it."
#[test]
fn a1_script_phases_are_denied_by_default_with_a_diagnostic_naming_the_phase_and_the_setting() {
    // The default mode is deny (the `scripts.mode` schema default), and
    // the diagnostic carries BOTH the phase and the setting.
    assert_eq!(TrustMode::default(), TrustMode::Deny);
    assert_eq!(
        resolved_default_scripts_mode().as_deref(),
        Some("deny"),
        "the config schema default is deny"
    );

    let error = decide_phase(&phase("GenerateHeaders", "echo hi"), TrustMode::Deny, None)
        .expect_err("deny refuses");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().to_string(), "HBR-2801");
    assert!(
        diagnostic
            .message()
            .contains("the shell script phase \"GenerateHeaders\""),
        "names the phase: {}",
        diagnostic.message()
    );
    assert!(
        diagnostic.message().contains("scripts.mode"),
        "names the setting: {}",
        diagnostic.message()
    );
    assert!(
        diagnostic
            .remediation()
            .contains("scripts.mode = \"declared\""),
        "the remediation names the permissive value: {}",
        diagnostic.remediation()
    );

    // The same refusal reaches the model's own gate: only a trust
    // decision (this crate) can flip `trusted` and clear HBR-0419.
    let record = phase("GenerateHeaders", "echo hi");
    assert_eq!(
        record
            .ensure_execution_allowed()
            .expect_err("the model gate stays closed")
            .diagnostic()
            .code()
            .to_string(),
        "HBR-0419"
    );
    let mut cleared = record.clone();
    cleared.trusted = true;
    assert!(cleared.ensure_execution_allowed().is_ok());
}

// HM-52 A2: "A declared-IO script in declared mode is cached by its
// declared inputs and its outputs replayed from CAS (invocation-counter
// test)."
#[test]
fn a2_a_declared_io_script_in_declared_mode_is_cached_by_its_declared_inputs_and_outputs_replayed_from_cas()
 {
    let root = scratch("a2");
    std::fs::write(root.join("in.txt"), b"payload\n").expect("writes the input");

    let policy = SandboxPolicy::from_declared(&["in.txt".to_owned()], &["out.txt".to_owned()])
        .expect("valid policy");
    let cas = CasStore::open(&root.join(".cas")).expect("opens the CAS");
    let cache = ActionCache::open(&root.join(".cas")).expect("opens the action cache");

    // The scripted seam `creates` the declared output; the run counter is
    // the fake's invocation count (the REAL /bin/sh lane is the A2
    // integration test below; both ride the same ToolDriver seam).
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["/bin/sh", "-c"], ToolResponse::plain(0, "", ""))
            .creates("out.txt", b"payload\n"),
    ]);
    let spec = ScriptSpec {
        name: Some("Gen".to_owned()),
        script: "cat in.txt > out.txt\n".to_owned(),
        declared_inputs: vec!["in.txt".to_owned()],
        declared_outputs: vec!["out.txt".to_owned()],
        env: BTreeMap::new(),
        tool_argv: vec!["/bin/sh".to_owned(), "-c".to_owned()],
        tool_fingerprint: hbr_fs::Digest::of_bytes(b"/bin/sh probe").to_hex(),
        always_out_of_date: false,
    };

    let first =
        run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("first run executes");
    assert!(!first.from_cache, "the first consult is a miss");
    assert_eq!(driver.invocations().len(), 1, "one real invocation");

    let second =
        run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("second consult hits");
    assert!(second.from_cache, "the outputs replayed from CAS");
    assert_eq!(
        driver.invocations().len(),
        1,
        "the invocation counter: the script did NOT run again"
    );
    assert_eq!(
        std::fs::read(root.join("out.txt")).expect("the replay wrote the output"),
        b"payload\n"
    );

    // The declared inputs are IN the key: editing the input re-runs.
    std::fs::write(root.join("in.txt"), b"payload v2\n").expect("edits the input");
    let third =
        run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("changed input re-runs");
    assert!(!third.from_cache, "a changed declared input invalidates");
    assert_eq!(driver.invocations().len(), 2, "the script ran again");

    // alwaysOutOfDate never caches: every consult runs, nothing is keyed.
    let always = ScriptSpec {
        always_out_of_date: true,
        ..spec.clone()
    };
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["/bin/sh", "-c"], ToolResponse::plain(0, "", ""))
            .creates("out.txt", b"payload\n"),
    ]);
    let one = run_declared(&always, &policy, &root, &driver, &cas, &cache)
        .expect("alwaysOutOfDate run 1");
    let two = run_declared(&always, &policy, &root, &driver, &cas, &cache)
        .expect("alwaysOutOfDate run 2");
    assert_eq!(one.key, None, "never keyed");
    assert_eq!(two.key, None, "never keyed");
    assert_eq!(
        driver.invocations().len(),
        2,
        "alwaysOutOfDate runs every time"
    );
    assert!(!one.from_cache && !two.from_cache);
}

// The A2 REAL-seam lane: the same action driven through `RealDriver` and
// the host `/bin/sh` (the sanctioned spawn site; the repo spawn-seam
// hygiene test routes every spawn through hbr-exec). Runs wherever
// /bin/sh exists — Linux CI included.
#[test]
fn a2_real_seam_the_invocation_counter_over_a_real_shell_run() {
    let root = scratch("a2-real");
    std::fs::write(root.join("in.txt"), b"payload\n").expect("writes the input");
    let policy = SandboxPolicy::from_declared(
        &["in.txt".to_owned()],
        &["out.txt".to_owned(), "count".to_owned()],
    )
    .expect("valid policy");
    let cas = CasStore::open(&root.join(".cas")).expect("opens the CAS");
    let cache = ActionCache::open(&root.join(".cas")).expect("opens the action cache");
    let driver = hbr_exec::RealDriver::new();

    // The script increments its own run counter and copies the input:
    // each REAL execution bumps the count, a cached replay must not.
    let spec = ScriptSpec {
        name: Some("Gen".to_owned()),
        script:
            "cat in.txt > out.txt; n=$(cat count 2>/dev/null || echo 0); echo $((n+1)) > count\n"
                .to_owned(),
        declared_inputs: vec!["in.txt".to_owned()],
        declared_outputs: vec!["out.txt".to_owned(), "count".to_owned()],
        env: BTreeMap::new(),
        tool_argv: vec!["/bin/sh".to_owned(), "-c".to_owned()],
        tool_fingerprint: hbr_fs::Digest::of_bytes(b"/bin/sh probe").to_hex(),
        always_out_of_date: false,
    };

    let first = run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("real run 1");
    assert!(!first.from_cache);
    assert_eq!(
        std::fs::read_to_string(root.join("count")).expect("the counter"),
        "1\n",
        "the script ran once"
    );

    let second =
        run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("real consult 2");
    assert!(second.from_cache, "replayed from CAS");
    assert_eq!(
        std::fs::read_to_string(root.join("count")).expect("the counter"),
        "1\n",
        "the replay did NOT run the script: the counter stays"
    );
}

// HM-52 A3: "The generated sandbox profile is deterministic and denies
// network and undeclared writes (golden)."
#[test]
fn a3_the_generated_sandbox_profile_is_deterministic_and_denies_network_and_undeclared_writes() {
    let root = std::path::Path::new("/repo");
    let policy = SandboxPolicy::from_declared(
        &[
            "Sources/in.txt".to_owned(),
            "Vendor/lib/config.txt".to_owned(),
        ],
        &["build/generated.h".to_owned()],
    )
    .expect("valid policy");

    // Determinism: same policy and root, same bytes.
    let first = policy.render(root);
    let second = policy.render(root);
    assert_eq!(
        first, second,
        "the profile is a pure function of its inputs"
    );

    // The denial spine is present and ordered: deny default first, the
    // declared allows, `deny network*` LAST (later rules win in SBPL).
    let deny_default = first.find("(deny default)").expect("deny default");
    let reads = first.find("(allow file-read*").expect("declared reads");
    let writes = first.find("(allow file-write*").expect("declared writes");
    let network = first.find("(deny network*)").expect("network denied");
    assert!(deny_default < reads && reads < writes && writes < network);
    assert!(
        first.contains("(subpath \"/repo/Sources/in.txt\")")
            && first.contains("(subpath \"/repo/build/generated.h\")"),
        "the declared IO subpaths are the only worktree allows:\n{first}"
    );
    assert!(
        !first.contains("/repo/build/other.h"),
        "no undeclared write allow exists"
    );

    // Golden: the byte-exact profile (HBR_UPDATE_GOLDENS=1 refreshes).
    let golden = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/script_profile_v1.txt");
    hbr_fixtures::golden_check_str(&golden, &first).expect("A3: the profile matches");

    // The wrapper is argv rewriting (ADR-0021 §2): profile rides `-p`,
    // never a second spawn seam. Off macOS the T2 lane runs unwrapped.
    let wrapped = policy.wrap_argv(
        &["/bin/sh".to_owned(), "-c".to_owned(), "x".to_owned()],
        root,
    );
    if cfg!(target_os = "macos") {
        assert_eq!(wrapped[0], "sandbox-exec");
        assert_eq!(wrapped[1], "-p");
        assert_eq!(wrapped[2], first, "the wrapped profile is the rendered one");
    } else {
        assert_eq!(wrapped[0], "/bin/sh", "the T2 lane runs unwrapped");
    }
}

// HM-52 A4: "trusted entries are keyed by script digest; editing the
// script revokes trust."
#[test]
fn a4_trusted_entries_are_keyed_by_script_digest_editing_the_script_revokes_trust() {
    let mut store = TrustStore::new();
    let original = TrustStore::script_digest("cat in.txt > out.txt\n");
    store.trust(&original, "trusted for the generator phase");
    assert_eq!(store.len(), 1);
    assert!(store.is_trusted(&original));

    // Editing the script = a different digest = no entry = denied again.
    let edited = TrustStore::script_digest("cat in.txt > out.txt; curl evil\n");
    assert!(
        !store.is_trusted(&edited),
        "the edited digest is not in the store"
    );
    let error = decide_phase(
        &phase("Gen", "cat in.txt > out.txt; curl evil\n"),
        TrustMode::Trusted,
        Some(&store),
    )
    .expect_err("the edited script is denied");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2801");
    assert!(
        error.diagnostic().message().contains("is not allowlisted"),
        "the trusted-mode refusal names the digest gap: {}",
        error.diagnostic().message()
    );

    // The allowlisted script passes in trusted mode.
    let allowed = decide_phase(
        &phase("Gen", "cat in.txt > out.txt\n"),
        TrustMode::Trusted,
        Some(&store),
    );
    assert_eq!(allowed, Ok(ScriptExecution::Trusted));

    // The store persists and reloads keyed by digest.
    let root = scratch("a4");
    let path = root.join(".hobereau/trust.toml");
    std::fs::create_dir_all(path.parent().expect("the parent")).expect("creates the dir");
    store.save(&path).expect("saves");
    let loaded = TrustStore::load(&path).expect("loads");
    assert!(loaded.is_trusted(&original) && !loaded.is_trusted(&edited));
}

// Scope: "sandbox violations reported with the denied path where
// obtainable" — the stderr scan through the driver seam.
#[test]
fn sandbox_violations_report_the_denied_path_where_obtainable() {
    let root = scratch("violation");
    let policy = SandboxPolicy::from_declared(&[], &["out.txt".to_owned()]).expect("valid policy");
    let cas = CasStore::open(&root.join(".cas")).expect("opens the CAS");
    let cache = ActionCache::open(&root.join(".cas")).expect("opens the action cache");

    // The scripted child fails with the classic sandbox refusal line.
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["/bin/sh", "-c"],
        ToolResponse::plain(
            1,
            "",
            "/bin/sh: /Users/dev/Build/undeclared.txt: Operation not permitted\n",
        ),
    )]);
    let spec = ScriptSpec {
        name: Some("Gen".to_owned()),
        script: "cat > /Users/dev/Build/undeclared.txt\n".to_owned(),
        declared_inputs: vec![],
        declared_outputs: vec!["out.txt".to_owned()],
        env: BTreeMap::new(),
        tool_argv: vec!["/bin/sh".to_owned(), "-c".to_owned()],
        tool_fingerprint: hbr_fs::Digest::of_bytes(b"/bin/sh probe").to_hex(),
        always_out_of_date: false,
    };
    let error = run_declared(&spec, &policy, &root, &driver, &cas, &cache)
        .expect_err("the violation refuses");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2802");
    assert!(
        error
            .diagnostic()
            .message()
            .contains("denied path /Users/dev/Build/undeclared.txt"),
        "the denied path is obtainable and reported: {}",
        error.diagnostic().message()
    );

    // A failure without an obtainable path reports honestly (P2).
    let detail = violation_detail(&scan_stderr(b"sh: Operation not permitted\n").expect("marker"));
    assert!(detail.contains("denied path not reported"), "{detail}");
}
