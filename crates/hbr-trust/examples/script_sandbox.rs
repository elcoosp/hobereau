//! HM-52 demo (script trust focus): the deny-by-default decision with its
//! `HBR-2801` diagnostic naming the phase and `scripts.mode`, the
//! deterministic sandbox profile render for a declared record (ADR-0021),
//! the declared-mode CAS-cached run over a scripted driver seam (the run
//! happens exactly once; the second consult replays from CAS — zero real
//! tool invocations, so the demo runs on Linux), and the digest-keyed
//! trust store whose entry an edited script loses.
//!
//! Run with: `cargo run -p hbr-trust --example script_sandbox`

use std::collections::BTreeMap;

use hbr_cas::{ActionCache, CasStore};
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_model::ScriptPhase;
use hbr_trust::{
    ScriptExecution, ScriptSpec, TrustError, TrustMode, TrustStore, decide_phase, run_declared,
    scan_stderr, violation_detail,
};

fn main() {
    // Scratch worktree: one declared input, one declared output.
    let root = std::env::temp_dir().join(format!("hbr-trust-example-{}", std::process::id()));
    std::fs::create_dir_all(&root).expect("creates the worktree");
    std::fs::write(root.join("inputs.txt"), b"1\n2\n3\n").expect("writes the input");

    // 1. The record (what an importer lowers: trusted=false).
    let phase = ScriptPhase {
        name: Some("GenerateHeaders".to_owned()),
        shell_script: "cat inputs.txt > generated.h\n".to_owned(),
        input_paths: vec!["inputs.txt".to_owned()],
        output_paths: vec!["generated.h".to_owned()],
        input_file_lists: None,
        output_file_lists: None,
        run_only_for_deployment_postprocessing: false,
        always_out_of_date: false,
        trusted: false,
    };

    // 2. Deny (default): the decision refuses with the phase and the
    //    setting that enables it (A1).
    match decide_phase(&phase, TrustMode::Deny, None) {
        Err(error @ TrustError::ScriptDenied { .. }) => {
            let diagnostic = error.diagnostic();
            println!(
                "A1 deny: {} refused; diagnostic {} — {}",
                diagnostic.message(),
                diagnostic.code(),
                diagnostic.remediation()
            );
        }
        other => panic!("deny mode must refuse, got {other:?}"),
    }

    // 3. Declared: the decision carries the sandbox policy; the profile
    //    render is deterministic, denies the network and undeclared
    //    writes (A3).
    let ScriptExecution::Declared(policy) =
        decide_phase(&phase, TrustMode::Declared, None).expect("declared allows")
    else {
        panic!("declared mode yields a Declared execution");
    };
    println!("A3 profile (deterministic):\n{}", policy.render(&root));

    // 4. Declared-mode run over the scripted seam: the fake is invoked
    //    once and `creates` the declared output; the outputs land in the
    //    manifest and the action cache (A2).
    let cas_dir = root.join(".cas");
    let cas = CasStore::open(&cas_dir).expect("opens the CAS");
    let cache = ActionCache::open(&cas_dir).expect("opens the action cache");
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["/bin/sh", "-c"], ToolResponse::plain(0, "", ""))
            .creates("generated.h", b"1\n2\n3\n"),
    ]);
    let spec = ScriptSpec {
        name: phase.name.clone(),
        script: phase.shell_script.clone(),
        declared_inputs: phase.input_paths.clone(),
        declared_outputs: phase.output_paths.clone(),
        env: BTreeMap::new(),
        tool_argv: vec!["/bin/sh".to_owned(), "-c".to_owned()],
        tool_fingerprint: hbr_fs::Digest::of_bytes(b"/bin/sh probe").to_hex(),
        always_out_of_date: phase.always_out_of_date,
    };
    let first = run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("first run");
    println!(
        "A2 first run: from_cache={} (the fake was invoked {} time(s))",
        first.from_cache,
        driver.invocations().len()
    );

    // 5. The second consult replays the outputs from CAS: the script does
    //    not run again — the invocation counter stays at 1 (A2).
    let second = run_declared(&spec, &policy, &root, &driver, &cas, &cache).expect("second run");
    println!(
        "A2 second run: from_cache={} (the fake was still invoked {} time(s))",
        second.from_cache,
        driver.invocations().len()
    );
    assert!(!first.from_cache && second.from_cache);
    assert_eq!(driver.invocations().len(), 1, "the cached run never spawns");

    // 6. Trusted entries are keyed by the script digest; editing the
    //    script revokes the trust (A4).
    let mut store = TrustStore::new();
    let digest = TrustStore::script_digest(&phase.shell_script);
    store.trust(&digest, "example: trusted by the session");
    let edited = "cat inputs.txt > generated.h\nrm -rf /\n";
    println!(
        "A4 trust: original trusted={} edited trusted={}",
        store.is_trusted(&digest),
        store.is_trusted(&TrustStore::script_digest(edited))
    );

    // 7. Violation reporting: a failed sandboxed run's stderr names the
    //    denied path where obtainable.
    let stderr = b"/bin/sh: /Users/dev/Build/secrets.txt: Operation not permitted\n";
    if let Some(violation) = scan_stderr(stderr) {
        println!("violation scan: {}", violation_detail(&violation));
    }
}
