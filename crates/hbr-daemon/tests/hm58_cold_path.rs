//! HM-58 A2 acceptance pins (T2). Each pin is quoted verbatim in a comment
//! above the test that encodes it (ROADMAP section C.5 / ARCHITECTURE
//! testing tiers). The cold fast path is driven through the real
//! `ColdFastPath` over the real `hbr_fs::StatCache`; A2's `StatCache
//! counter` is `StatCache::rehashes`, and "zero tool invocations" is the
//! `UpToDate` verdict that makes the CLI skip the scheduler (the journal
//! records no `Event::ToolExec`).

use std::collections::BTreeMap;

use hbr_daemon::cold_path::{ColdFastPath, ColdVerdict};
use hbr_daemon::fingerprint::EnvWhitelist;
use hbr_fs::StatCache;

/// A scratch repo with a tracked `hobereau.toml`. The file's mtime is set
/// into the settled past so the `StatCache`'s racy-window re-hash does not
/// fire on the second consult — a persisted cache's entry is settled (its
/// `recorded_at` is from the prior build, well past the 1s racy window); the
/// fresh-write racy window is HM-04's guard against a stale mtime, not the
/// no-change behavior A2 pins.
fn scratch_repo(content: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("hobereau.toml");
    std::fs::write(&path, content).expect("config");
    let times = std::fs::FileTimes::new()
        .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60));
    let _ = std::fs::File::open(&path).and_then(|f| f.set_times(times));
    dir
}

/// The default env whitelist + an empty request env (the cold-probe case).
fn empty_env() -> (EnvWhitelist, BTreeMap<String, String>) {
    (EnvWhitelist::default_build(), BTreeMap::new())
}

// A2: "A cold no-change rebuild performs zero tool invocations and zero
// content hashing (journal and StatCache counter)."
#[test]
fn a2_cold_no_change_zero_tools_and_zero_hashing() {
    let dir = scratch_repo("name = \"cold\"\n");
    let root = dir.path();
    let stat_cache = StatCache::new();
    let (env, request_env) = empty_env();
    let mut cold = ColdFastPath::new(env);

    // The first consult is a miss: the StatCache hashes the tracked file
    // once (rehashes increments), and the caller records the fingerprint
    // after the real build.
    let miss = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the first consult stats");
    let first_fingerprint = match miss {
        ColdVerdict::Miss { fingerprint } => fingerprint,
        other @ ColdVerdict::UpToDate { .. } => {
            panic!("the first consult is a miss, got {other:?}")
        }
    };
    let hashed_once = stat_cache.rehashes();
    assert!(
        hashed_once > 0,
        "the cold cache hashed the tracked file once"
    );

    // The caller records the last-build fingerprint (the CLI does this
    // after a real build).
    cold.record(first_fingerprint);

    // The no-change rebuild: the StatCache tuples match, so the parallel
    // stat pass re-hashes nothing (rehashes unchanged), and the verdict is
    // UpToDate — the CLI skips the scheduler, so the journal records zero
    // `Event::ToolExec` (zero tool invocations).
    let rehashes_before = stat_cache.rehashes();
    let verdict = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the no-change consult stats");
    assert!(
        matches!(verdict, ColdVerdict::UpToDate { .. }),
        "the no-change rebuild is up to date (zero tool invocations)"
    );
    assert_eq!(
        stat_cache.rehashes(),
        rehashes_before,
        "A2: zero content hashing (the StatCache rehashes counter is unchanged)"
    );
    assert_eq!(
        stat_cache.rehashes(),
        hashed_once,
        "no additional hash since the first build"
    );
}

/// A2 corollary: a changed project file busts the cold fast path (the
/// fingerprint keys the manifest digests, scope verbatim), forcing a real
/// build (a Miss — the scheduler runs, tools invoke, the `StatCache` re-hashes
/// the changed bytes).
#[test]
fn a2_changed_project_file_busts_the_cold_fast_path() {
    let dir = scratch_repo("name = \"v1\"\n");
    let root = dir.path();
    let stat_cache = StatCache::new();
    let (env, request_env) = empty_env();
    let mut cold = ColdFastPath::new(env);
    let miss = cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the first consult stats");
    let fingerprint = match miss {
        ColdVerdict::Miss { fingerprint } => fingerprint,
        other @ ColdVerdict::UpToDate { .. } => {
            panic!("the first consult is a miss, got {other:?}")
        }
    };
    cold.record(fingerprint);
    // The no-change rebuild is up to date.
    assert!(
        matches!(
            cold.consult(&stat_cache, root, &request_env, None)
                .expect("the no-change consult"),
            ColdVerdict::UpToDate { .. }
        ),
        "the no-change rebuild is up to date"
    );
    // Change the project file: the new digest busts the fingerprint.
    std::fs::write(root.join("hobereau.toml"), "name = \"v2-changed\"\n").expect("config v2");
    assert!(
        matches!(
            cold.consult(&stat_cache, root, &request_env, None)
                .expect("the changed consult stats"),
            ColdVerdict::Miss { .. }
        ),
        "a changed project file busts the cold fast path"
    );
}

/// A2 corollary: a changed env whitelist value busts the cold fast path
/// (the fingerprint includes the env whitelist, scope verbatim).
#[test]
fn a2_changed_env_busts_the_cold_fast_path() {
    let dir = scratch_repo("name = \"env\"\n");
    let root = dir.path();
    let stat_cache = StatCache::new();
    let env = EnvWhitelist::default_build();
    let mut request_env = BTreeMap::new();
    request_env.insert("DEVELOPER_DIR".to_owned(), "/x".to_owned());
    let mut cold = ColdFastPath::new(env);
    let fingerprint = match cold
        .consult(&stat_cache, root, &request_env, None)
        .expect("the first consult stats")
    {
        ColdVerdict::Miss { fingerprint } => fingerprint,
        other @ ColdVerdict::UpToDate { .. } => {
            panic!("the first consult is a miss, got {other:?}")
        }
    };
    cold.record(fingerprint);
    assert!(
        matches!(
            cold.consult(&stat_cache, root, &request_env, None)
                .expect("the no-change consult"),
            ColdVerdict::UpToDate { .. }
        ),
        "the no-change rebuild is up to date"
    );
    request_env.insert("DEVELOPER_DIR".to_owned(), "/other".to_owned());
    assert!(
        matches!(
            cold.consult(&stat_cache, root, &request_env, None)
                .expect("the changed-env consult"),
            ColdVerdict::Miss { .. }
        ),
        "a changed env whitelist value busts the cold fast path"
    );
}
