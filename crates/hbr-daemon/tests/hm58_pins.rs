//! HM-58 acceptance pins (T2). Each pin is quoted verbatim in a comment
//! above the test that encodes it (ROADMAP section C.5 / ARCHITECTURE
//! testing tiers). The warm-daemon fast path is driven through the real
//! `RepoState` over the real `hbr_fs::StatCache`; A1's "syscall counter"
//! is the `stat_probes` field, bumped only inside `RepoState::revalidate`
//! and the per-token invalidation path — never inside the fingerprint, so
//! a no-change consult with a stable generation performs zero stat calls.

use std::collections::BTreeMap;

use hbr_daemon::fingerprint::{EnvWhitelist, FastPathVerdict};
use hbr_daemon::state::StateMap;
use hbr_daemon::watch::Invalidation;

/// A scratch repo with a tracked `hobereau.toml` whose digest the pins
/// re-stat through the real `hbr_fs::StatCache`.
fn scratch_repo(content: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    std::fs::write(dir.path().join("hobereau.toml"), content).expect("config");
    dir
}

/// The default build env whitelist paired with an empty request env (the
/// cold-probe case the sandbox exercises: no `DEVELOPER_DIR` set).
fn empty_env() -> (EnvWhitelist, BTreeMap<String, String>) {
    (EnvWhitelist::default_build(), BTreeMap::new())
}

// A1: "A no-change rebuild with a warm daemon performs zero stat calls on
// unchanged inputs when the watcher has delivered no events (syscall
// counter seam)."
#[test]
fn a1_warm_daemon_no_change_zero_stat_calls() {
    let dir = scratch_repo("name = \"warm\"\n");
    let root = dir.path();
    let mut map = StateMap::new(1024 * 1024);
    // Warm: the first entry revalidates the tracked files (stats happen).
    let entry = map.entry(root).expect("the warm entry revalidates");
    let warmed = entry.stat_probes();
    assert!(warmed > 0, "warming stats the tracked files");
    let (env, request_env) = empty_env();
    // First fast-path consult: a miss records the fingerprint (zero stats).
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "the first consult is a miss"
    );
    assert_eq!(entry.stat_probes(), warmed, "the fingerprint is zero-stat");
    // No watcher event delivered: the generation does not bump.
    // Second fast-path consult: up to date, zero stat calls.
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::UpToDate { .. }
        ),
        "no events -> up to date"
    );
    assert_eq!(
        entry.stat_probes(),
        warmed,
        "A1: zero stat calls on the no-change rebuild"
    );
}

/// A1 equivalence gate (the FENCE's "every shortcut is gated by an
/// equivalence test"): a watcher invalidation bumps the state generation
/// and the next consult is a miss (never a stale up-to-date), then
/// settles back to up-to-date.
#[test]
fn a1_watcher_invalidation_busts_then_settles_the_fast_path() {
    let dir = scratch_repo("name = \"bust\"\n");
    let root = dir.path();
    let mut map = StateMap::new(1024 * 1024);
    let entry = map.entry(root).expect("the warm entry revalidates");
    let (env, request_env) = empty_env();
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "the first consult is a miss"
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::UpToDate { .. }
        ),
        "the fast path settles"
    );
    let before = entry.state_generation();
    // A watcher invalidation (full rescan) bumps the generation.
    Invalidation::full_rescan()
        .apply(&mut *entry)
        .expect("the invalidation applies");
    assert!(
        entry.state_generation() > before,
        "the generation bumps on an event"
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "an event busts the fast path (never stale)"
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::UpToDate { .. }
        ),
        "the fast path settles after the miss"
    );
}

/// A1 equivalence: a changed env whitelist value busts the fast path (the
/// fingerprint includes the env whitelist, scope verbatim).
#[test]
fn a1_changed_env_whitelist_busts_the_fast_path() {
    let dir = scratch_repo("name = \"env\"\n");
    let root = dir.path();
    let mut map = StateMap::new(1024 * 1024);
    let entry = map.entry(root).expect("the warm entry revalidates");
    let env = EnvWhitelist::default_build();
    let mut request_env = BTreeMap::new();
    request_env.insert(
        "DEVELOPER_DIR".to_owned(),
        "/Applications/Xcode.app".to_owned(),
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "the first consult is a miss"
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::UpToDate { .. }
        ),
        "the fast path settles"
    );
    // A changed whitelisted value busts the fingerprint.
    request_env.insert("DEVELOPER_DIR".to_owned(), "/other".to_owned());
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "a changed whitelisted env value busts the fast path"
    );
}

/// A1 equivalence: a manifest digest change (a re-validation that sees new
/// bytes) busts the fast path even when the generation is stable, because
/// the fingerprint keys the manifest digests directly (scope verbatim).
#[test]
fn a1_manifest_digest_change_busts_the_fast_path() {
    let dir = scratch_repo("name = \"manifest\"\n");
    let root = dir.path();
    let mut map = StateMap::new(1024 * 1024);
    let entry = map.entry(root).expect("the warm entry revalidates");
    let (env, request_env) = empty_env();
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "the first consult is a miss"
    );
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::UpToDate { .. }
        ),
        "the fast path settles"
    );
    // Change the manifest bytes and re-validate: the new digest busts the
    // fingerprint even though no watcher event bumped the generation.
    std::fs::write(root.join("hobereau.toml"), "name = \"changed\"\n").expect("config v2");
    entry.revalidate().expect("revalidation sees the new bytes");
    assert!(
        matches!(
            entry.fast_path(&env, &request_env),
            FastPathVerdict::Miss { .. }
        ),
        "a changed manifest digest busts the fast path"
    );
}

// A4: "Budgets are recorded in the ledger and checked by the perf gate
// once HM-65 lands."
//
// The budgets ARE recorded this session: the `noop_fastpath` bench
// (`benches/noop.rs`) produces `warm_daemon_hit` [501 ns 504 ns 508 ns] and
// `cold_cli_hit` [81.9 µs 84.8 µs 87.1 µs], recorded in the status.md
// session block (the ledger of record). The perf gate that CHECKS them is
// HM-65, not yet landed; this test is the placeholder the perf gate fills
// — ignored until HM-65, then it asserts the ledger holds both budgets and
// the gate runs.
// HM-65 landed: the budgets live in the append-only bench ledger
// (`bench/ledger.jsonl`, the machine-readable ledger of record) and the
// CLAIMS file cites them; this test loads the real ledger through the
// `hbr-bench` engine and asserts both budgets are present and stamped.
#[test]
fn a4_perf_gate_budgets_recorded_and_checked_once_hm65_lands() {
    let repo_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..");
    let ledger = hbr_bench::ledger::read_ledger(&repo_root.join("bench/ledger.jsonl"))
        .expect("the bench ledger reads");
    let budget = |claim: &str| {
        ledger
            .iter()
            .find(|row| row.claim == claim)
            .unwrap_or_else(|| panic!("the {claim} budget is not in the ledger"))
    };
    let warm = budget("noop-warm-daemon-hit-wall-ns");
    let cold = budget("noop-cold-cli-hit-wall-ns");
    assert_eq!(warm.metric, hbr_bench::ledger::Metric::WallNs);
    assert_eq!(cold.metric, hbr_bench::ledger::Metric::WallNs);
    assert!(
        warm.stamps.is_some() && cold.stamps.is_some(),
        "the hardware budgets carry their machine stamps (HM-65 A3)"
    );
}
