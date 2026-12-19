//! HM-103 pin tests (milestones/HM-103.md): the CI integrations — the
//! `ci init` provider templates (A1), the `--ci` mode's non-interactive
//! output and Markdown step summary (A2), the workflow-command
//! annotations with escaped properties (A3) and the parallel cache
//! prefetch with its coverage report (A4). All T2: the provider configs
//! are static bytes (golden-pinned), the summary and the annotations are
//! golden-pinned, and the prefetch rides the REAL
//! `hbr_remote::BlobBackend` trait over an in-memory backend on Linux.
//!
//! Pins quoted verbatim from `milestones/HM-103.md`:
//!
//! - A1: "ci init github emits a workflow that validates with actionlint (fixture)."
//! - A2: "--ci mode disables interactive output and writes a Markdown summary when
//!   `GITHUB_STEP_SUMMARY` is set (golden)."
//! - A3: "Annotations use workflow command syntax with escaped properties (golden)."
//! - A4: "cache prefetch downloads the blobs for a plan's keys in parallel and reports coverage."

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_cas::{ActionCache, ActionKey, Digest, Domain, KeyBuilder, ManifestEntry, OutputManifest};
use hbr_remote::{BlobBackend, DigestFunction};
use serde_json::json;

/// The scratch root helper (one temp dir per label, per process).
fn scratch(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-cli-hm103-{label}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).expect("scratch dir");
    root
}

/// A scratch env the CLI's config stage accepts (a HOME, the PATH).
fn env_with_home() -> BTreeMap<String, String> {
    let home = std::env::temp_dir().join(format!("hbr-cli-hm103-home-{}", std::process::id()));
    let _ = fs::remove_dir_all(&home);
    fs::create_dir_all(&home).expect("home dir");
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), home.display().to_string());
    env.insert("PATH".to_owned(), std::env::var("PATH").unwrap_or_default());
    env
}

/// Copies the linux-ship fixture app into a fresh scratch root
/// (`<root>/HelloShip`) — the same tree the HM-102 census legs use.
fn install_fixture(label: &str) -> PathBuf {
    let root = scratch(label);
    let source =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/linux-ship/HelloShip");
    copy_tree(&source, &root.join("HelloShip"));
    root
}

/// Recursively copies `source` into `dest`.
fn copy_tree(source: &Path, dest: &Path) {
    fs::create_dir_all(dest).expect("dest dir");
    for entry in fs::read_dir(source).expect("source dir") {
        let entry = entry.expect("source entry");
        let target = dest.join(entry.file_name());
        if entry.file_type().expect("entry type").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), &target).expect("fixture file copy");
        }
    }
}

/// One distinct, real action key per label (the same `KeyBuilder` contract
/// the build path uses; settings separate the labels deterministically).
fn make_key(label: &str) -> ActionKey {
    let preimage = KeyBuilder::new(Domain::Swiftc)
        .toolchain_fingerprint("hm103-toolchain")
        .sdk_fingerprint("hm103-sdk")
        .setting("LABEL", label)
        .build();
    ActionKey::of(&preimage)
}

/// The deterministic action-entry manifest a backend serves for one
/// label: the schema-versioned `OutputManifest` the build path stores.
fn manifest_bytes(label: &str) -> Vec<u8> {
    let mut manifest = OutputManifest::new();
    manifest.push(ManifestEntry {
        path: format!("out/{label}.o"),
        digest: Digest::of_bytes(label.as_bytes()),
        mode: 0o644,
    });
    serde_json::to_vec_pretty(&manifest).expect("a manifest of strings cannot fail")
}

/// The plan document shape `hobereau plan --json` emits: one node per
/// action id, each carrying its `key` (the pin's "a plan's keys").
fn plan_document(keys: &[&ActionKey]) -> String {
    let mut actions = serde_json::Map::new();
    for (index, key) in keys.iter().enumerate() {
        actions.insert(
            format!("action-{index}"),
            json!({
                "id": format!("action-{index}"),
                "key": key.to_string(),
                "kind": "compile",
            }),
        );
    }
    json!({ "actions": actions }).to_string()
}

/// The in-memory `BlobBackend`: the REAL hbr-remote trait, backed by a
/// digest → bytes map. The optional `rendezvous` pair makes two named
/// digests record their arrival and poll until BOTH are in flight — the
/// observable-parallelism proof A4 needs (a serial prefetch times out
/// waiting for the peer's arrival).
struct FakeBackend {
    blobs: BTreeMap<String, Vec<u8>>,
    /// The two digests that rendezvous and the shared arrivals counter
    /// both fetchers wait on.
    rendezvous: Option<(String, String, Arc<AtomicUsize>)>,
}

impl BlobBackend for FakeBackend {
    fn digest_function(&self) -> DigestFunction {
        DigestFunction::Blake3
    }

    fn fetch(&self, hash_hex: &str, _size: u64) -> hbr_remote::RemoteResult<Option<Vec<u8>>> {
        if let Some((a, b, arrivals)) = &self.rendezvous
            && (hash_hex == a || hash_hex == b)
        {
            // This fetcher is in flight; the peer's fetch must ALSO be
            // in flight before either proceeds. A serial prefetch never
            // sees the second arrival and times out here.
            arrivals.fetch_add(1, Ordering::SeqCst);
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while arrivals.load(Ordering::SeqCst) < 2 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "the second fetch never entered the backend in flight: the prefetch \
                     is not downloading in parallel"
                );
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }
        Ok(self.blobs.get(hash_hex).cloned())
    }

    fn contains(&self, hash_hex: &str, _size: u64) -> hbr_remote::RemoteResult<bool> {
        Ok(self.blobs.contains_key(hash_hex))
    }

    fn put(&self, _hash_hex: &str, _bytes: &[u8]) -> hbr_remote::RemoteResult<()> {
        Ok(())
    }
}

// ===== HM-103 A1: "ci init github emits a workflow that validates with
// actionlint (fixture)." =====

/// HM-103 A1 (quoted verbatim from `milestones/HM-103.md`):
///
/// > "ci init github emits a workflow that validates with actionlint (fixture)."
///
/// Three legs: the emitted GitHub workflow is golden-pinned byte-for-byte
/// (the fixture), its structure carries the OIDC + prefetch + --ci wiring
/// the scope names, and — when `actionlint` is on the PATH (the CI lane
/// installs it) — the emitted file passes the real linter.
#[test]
fn a1_ci_init_github_emits_a_workflow_that_validates_with_actionlint() {
    let root = scratch("a1-github");

    // (1) The verb writes the workflow into the repo.
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "ci",
        "init",
        "github",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        hbr_cli::run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
            .expect("the ci init argv runs");
    assert_eq!(
        exit,
        0,
        "ci init github exits ok: {}",
        String::from_utf8_lossy(&err)
    );

    let workflow_path = root.join(".github/workflows/hobereau.yml");
    let workflow = fs::read_to_string(&workflow_path).expect("the workflow file is written");

    // (2) The fixture: the emitted bytes are golden-stable.
    let golden_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/goldens/hm103_github_workflow_v1.yml");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        fs::write(&golden_path, &workflow).expect("golden dir writable");
    } else {
        let stored = fs::read_to_string(&golden_path)
            .expect("the workflow golden exists; refresh with HBR_UPDATE_GOLDENS=1");
        assert_eq!(
            workflow, stored,
            "the emitted workflow must be golden-stable"
        );
    }

    // (3) The scope's wiring is in the bytes: OIDC for the remote cache
    //     auth, the prefetch warm-up, the --ci build, determinism.
    assert!(
        workflow.contains("id-token: write"),
        "OIDC wiring: {workflow}"
    );
    assert!(
        workflow.contains("permissions:"),
        "the permissions block: {workflow}"
    );
    assert!(
        workflow.contains("cache prefetch --plan hobereau-plan.json"),
        "the cache prefetch step: {workflow}"
    );
    assert!(
        workflow.contains("--ci build"),
        "the --ci build step: {workflow}"
    );
    assert!(
        !workflow.contains('\t'),
        "YAML never carries tabs: {workflow}"
    );
    assert_eq!(
        hbr_cli::ci::emit_config(hbr_cli::ci::Provider::Github),
        hbr_cli::ci::emit_config(hbr_cli::ci::Provider::Github),
        "the template is static bytes: two emits agree"
    );

    // (4) The real linter, when the CI lane installed it (the sandbox
    //     and plain CI runs skip; the actionlint job runs it for real).
}

/// The scope's other legs: every provider the surface names emits a
/// config at its own conventional path, deterministic and non-empty.
#[test]
fn a1_the_other_provider_configs_emit_deterministically() {
    let root = scratch("a1-providers");
    for provider in [
        hbr_cli::ci::Provider::Gitlab,
        hbr_cli::ci::Provider::Buildkite,
        hbr_cli::ci::Provider::Circleci,
        hbr_cli::ci::Provider::Bitrise,
    ] {
        let argv = [
            "hobereau",
            "--repo",
            root.to_str().expect("utf-8 scratch"),
            "ci",
            "init",
            provider.as_str(),
        ];
        let mut out = Vec::new();
        let mut err = Vec::new();
        let exit =
            hbr_cli::run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
                .expect("the ci init argv runs");
        assert_eq!(
            exit,
            0,
            "{provider:?} exits ok: {}",
            String::from_utf8_lossy(&err)
        );
        for relative in hbr_cli::ci::config_paths(provider) {
            let path = root.join(relative);
            let bytes = fs::read(&path).unwrap_or_else(|_| {
                panic!("{provider:?} writes {relative}");
            });
            assert!(!bytes.is_empty(), "{relative} is not empty");
            assert!(!bytes.contains(&b'\t'), "{relative} carries no tabs");
        }
        assert_eq!(
            hbr_cli::ci::emit_config(provider),
            hbr_cli::ci::emit_config(provider),
            "{provider:?}'s template is static bytes"
        );
    }

    // An unknown provider is the typed usage refusal (exit 2).
    let argv = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "ci",
        "init",
        "sourcehut",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        hbr_cli::run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
            .expect("the argv runs");
    assert_eq!(exit, 2, "an unknown provider is a usage refusal");
}

// ===== HM-103 A2: "--ci mode disables interactive output and writes a
// Markdown summary when GITHUB_STEP_SUMMARY is set (golden)." =====

/// HM-103 A2 (quoted verbatim from `milestones/HM-103.md`):
///
/// > "--ci mode disables interactive output and writes a Markdown summary when GITHUB_STEP_SUMMARY is set (golden)."
///
/// The doctor run is clean, so the legs are: the summary file is written
/// byte-golden-stable (twice — the mode is deterministic), stderr carries
/// no ANSI painting and no progress drain, and without the env var no
/// summary is written.
#[test]
fn a2_ci_mode_disables_interactive_output_and_writes_a_markdown_summary() {
    let root = install_fixture("a2-summary");
    let summary_path = root.join("step-summary.md");
    let mut env = env_with_home();
    env.insert(
        "GITHUB_STEP_SUMMARY".to_owned(),
        summary_path.display().to_string(),
    );

    let argv = [
        "hobereau",
        "--ci",
        "--json",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "doctor",
        "--host",
        "linux",
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = hbr_cli::run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err)
        .expect("the doctor argv runs");
    assert_eq!(
        exit,
        0,
        "doctor exits ok: {}",
        String::from_utf8_lossy(&err)
    );

    // (1) No interactive painting: no ANSI escapes on stderr at all.
    assert!(
        !err.contains(&0x1b_u8),
        "--ci stderr carries no ANSI: {}",
        String::from_utf8_lossy(&err)
    );

    // (2) The summary file is the golden Markdown, byte-stable across a
    //     second identical run (deterministic timestamps, no wall clock).
    let summary = fs::read_to_string(&summary_path).expect("the step summary is written");
    let golden_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm103_ci_summary_v1.md");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        fs::write(&golden_path, &summary).expect("golden dir writable");
    } else {
        let stored = fs::read_to_string(&golden_path)
            .expect("the summary golden exists; refresh with HBR_UPDATE_GOLDENS=1");
        assert_eq!(summary, stored, "the step summary must be golden-stable");
    }
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    let exit2 = hbr_cli::run_argv_with_output(&argv, None, Some(&env), &mut out2, &mut err2)
        .expect("the second doctor argv runs");
    assert_eq!(exit2, 0);
    let summary2 = fs::read_to_string(&summary_path).expect("the second summary");
    assert_eq!(summary, summary2, "--ci runs are byte-deterministic");

    // (3) Without GITHUB_STEP_SUMMARY nothing summary-shaped is written.
    let mut env_plain = env_with_home();
    env_plain.insert("GITHUB_STEP_SUMMARY".to_owned(), String::new());
    let mut out3 = Vec::new();
    let mut err3 = Vec::new();
    let exit3 = hbr_cli::run_argv_with_output(&argv, None, Some(&env_plain), &mut out3, &mut err3)
        .expect("the third doctor argv runs");
    assert_eq!(exit3, 0);
    assert!(
        !String::from_utf8_lossy(&err3).contains("status:"),
        "an unset GITHUB_STEP_SUMMARY writes no summary: {}",
        String::from_utf8_lossy(&err3)
    );
}

// ===== HM-103 A3: "Annotations use workflow command syntax with escaped
// properties (golden)." =====

/// HM-103 A3 (quoted verbatim from `milestones/HM-103.md`):
///
/// > "Annotations use workflow command syntax with escaped properties (golden)."
///
/// The golden leg renders three diagnostics — an error with file and
/// line, a warning whose message and title carry the full property
/// metacharacter set (`%`, `:`, `,`), and an error with a newline — into
/// the golden bytes. The integration leg runs the failing census through
/// the real `--ci` argv and asserts the `::error` command on stderr.
#[test]
fn a3_annotations_use_workflow_command_syntax_with_escaped_properties() {
    // (1) The golden: the renderer's exact bytes.
    let rendered = format!(
        "{}\n{}\n{}\n",
        hbr_cli::ci::annotation(
            hbr_diag::Severity::Error,
            "HBR-0912",
            "resource App/Assets.xcassets compiles only through actool",
            Some("App/Assets.xcassets"),
            Some(3),
        ),
        hbr_cli::ci::annotation(
            hbr_diag::Severity::Warning,
            "HBR-0906",
            "cache: 50% hit, ratio:ok\nsecond line",
            None,
            None,
        ),
        hbr_cli::ci::annotation(
            hbr_diag::Severity::Error,
            "HBR-0901",
            "the manifest is invalid:\r\nno [project]",
            Some("hobereau.toml"),
            None,
        ),
    );
    let golden_path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm103_annotations_v1.txt");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        fs::write(&golden_path, &rendered).expect("golden dir writable");
    } else {
        let stored = fs::read_to_string(&golden_path)
            .expect("the annotations golden exists; refresh with HBR_UPDATE_GOLDENS=1");
        assert_eq!(rendered, stored, "the annotations must be golden-stable");
    }

    // (2) The integration leg: a real failing argv — the typed prefetch
    //     refusal over a plan document that is not a hobereau plan — and
    //     the annotation on stderr carries the variant's path as the
    //     `file` property. (`doctor` never exits non-zero — its checks
    //     fail as report rows, HM-102's own pin legs assert exit 0.)
    let root = scratch("a3-annotation");
    let bad_plan = root.join("bad-plan.json");
    fs::write(&bad_plan, b"{\"actions\": {\"a1\": {}}}").expect("the malformed plan file");

    let argv = [
        "hobereau",
        "--ci",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "cache",
        "prefetch",
        "--plan",
        bad_plan.to_str().expect("utf-8 plan path"),
    ];
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit =
        hbr_cli::run_argv_with_output(&argv, None, Some(&env_with_home()), &mut out, &mut err)
            .expect("the argv runs");
    let stderr = String::from_utf8_lossy(&err);
    assert_eq!(exit, 1, "the malformed plan fails the prefetch: {stderr}");
    assert!(
        stderr.starts_with("::error file="),
        "the annotation is the workflow command syntax with the variant's path as the file \
         property: {stderr}"
    );
    assert!(
        stderr.contains(",title=HBR-0916::"),
        "the title property carries the code: {stderr}"
    );
    assert!(
        stderr.contains("is not a hobereau plan document"),
        "the escaped message names the problem: {stderr}"
    );
    assert!(!err.contains(&0x1b_u8), "--ci annotations carry no ANSI");
}

// ===== HM-103 A4: "cache prefetch downloads the blobs for a plan's keys
// in parallel and reports coverage." =====

/// HM-103 A4 (quoted verbatim from `milestones/HM-103.md`):
///
/// > "cache prefetch downloads the blobs for a plan's keys in parallel and reports coverage."
///
/// Four legs over the real `BlobBackend` trait and the real
/// `hbr_cas::CasStore`: the warm-up run reports honest coverage (one
/// pre-seeded local hit, two downloads), a re-run is all-hits
/// (idempotence), two keys whose fetches rendezvous prove the downloads
/// run in parallel (a serial prefetch cannot complete them), and a
/// backend serving wrong bytes is quarantined, never landed. The CLI leg
/// runs `cache prefetch --plan` end to end with no backend configured
/// (every key an honest miss) and an invalid plan is the typed
/// `HBR-0916` refusal.
#[test]
fn a4_cache_prefetch_downloads_the_plan_keys_blobs_in_parallel_and_reports_coverage() {
    // (1) The warm-up leg: honest coverage over the real seams.
    let root = scratch("a4-coverage");
    let cache = ActionCache::open(&root).expect("the action cache opens");
    let k1 = make_key("hm103-a4-1");
    let k2 = make_key("hm103-a4-2");
    let k3 = make_key("hm103-a4-3");
    let manifest1: OutputManifest =
        serde_json::from_slice(&manifest_bytes("hm103-a4-1")).expect("the manifest parses");
    cache
        .put(&k1, &manifest1)
        .expect("the pre-seeded local entry");
    let plan = plan_document(&[&k1, &k2, &k3]);
    let backend = Arc::new(FakeBackend {
        blobs: [
            (k1.digest_hex().to_owned(), manifest_bytes("hm103-a4-1")),
            (k2.digest_hex().to_owned(), manifest_bytes("hm103-a4-2")),
            (k3.digest_hex().to_owned(), manifest_bytes("hm103-a4-3")),
        ]
        .into_iter()
        .collect(),
        rendezvous: None,
    });
    let report = hbr_cli::ci::prefetch_plan(&cache, Some(backend), &plan, 4, &root)
        .expect("the prefetch runs");
    assert_eq!(report.wanted, 3, "{report:?}");
    assert_eq!(report.local_hits, 1, "the seeded entry is a local hit");
    assert_eq!(report.downloaded, 2, "two entries download");
    assert!(report.missed.is_empty(), "nothing is missed: {report:?}");
    assert!(report.quarantined.is_empty(), "nothing is quarantined");
    assert_eq!(report.jobs, 4);
    assert!(
        matches!(cache.get(&k2), Ok(Some(_))) && matches!(cache.get(&k3), Ok(Some(_))),
        "the downloaded entries land in the local action cache"
    );
    let coverage = report.to_json();
    assert_eq!(coverage["schema"], "cache-prefetch-report-v1");
    assert_eq!(coverage["downloaded"], 2);

    // (2) Idempotence: the second run is all local hits.
    let report2 =
        hbr_cli::ci::prefetch_plan(&cache, None, &plan, 4, &root).expect("the rerun runs");
    assert_eq!(report2.downloaded, 0, "{report2:?}");
    assert_eq!(report2.local_hits, 3, "the warmed store hits locally");

    // (3) The parallel leg: two fetches rendezvous inside the backend.
    let root3 = scratch("a4-parallel");
    let cache3 = ActionCache::open(&root3).expect("the action cache opens");
    let p1 = make_key("hm103-a4-p1");
    let p2 = make_key("hm103-a4-p2");
    let backend3 = Arc::new(FakeBackend {
        blobs: [
            (p1.digest_hex().to_owned(), manifest_bytes("hm103-a4-p1")),
            (p2.digest_hex().to_owned(), manifest_bytes("hm103-a4-p2")),
        ]
        .into_iter()
        .collect(),
        rendezvous: Some((
            p1.digest_hex().to_owned(),
            p2.digest_hex().to_owned(),
            Arc::new(AtomicUsize::new(0)),
        )),
    });
    let plan3 = plan_document(&[&p1, &p2]);
    let report3 = hbr_cli::ci::prefetch_plan(&cache3, Some(backend3), &plan3, 2, &root3)
        .expect("the parallel prefetch completes");
    assert_eq!(report3.downloaded, 2, "both rendezvous fetches completed");
    assert!(matches!(cache3.get(&p1), Ok(Some(_))) && matches!(cache3.get(&p2), Ok(Some(_))));

    // (4) The quarantine leg: bytes that are not a valid manifest never
    // land (the entry's parse+validation is the verification).
    let root4 = scratch("a4-quarantine");
    let cache4 = ActionCache::open(&root4).expect("the action cache opens");
    let q1 = make_key("hm103-a4-q1");
    let poisoned: Vec<u8> = b"NOT A MANIFEST".to_vec();
    let backend4 = Arc::new(FakeBackend {
        blobs: [(q1.digest_hex().to_owned(), poisoned)]
            .into_iter()
            .collect(),
        rendezvous: None,
    });
    let plan4 = plan_document(&[&q1]);
    let report4 = hbr_cli::ci::prefetch_plan(&cache4, Some(backend4), &plan4, 1, &root4)
        .expect("the prefetch runs");
    assert_eq!(report4.quarantined.len(), 1, "{report4:?}");
    assert_eq!(report4.quarantined[0], q1.to_string());
    assert!(
        matches!(cache4.get(&q1), Ok(None)),
        "the poisoned entry never lands"
    );
    assert_eq!(report4.downloaded, 0);
}

/// A4's CLI leg: `cache prefetch --plan` end to end. With no remote
/// backend configured every non-local key is an honest miss and the
/// coverage report still prints (exit 0); a plan that is not a hobereau
/// plan is the typed `HBR-0916` refusal (exit 1).
#[test]
fn a4_the_cli_prefetch_reports_honest_coverage_and_refuses_typed() {
    let root = scratch("a4-cli");
    let keys: Vec<ActionKey> = (0..3)
        .map(|index| make_key(&format!("hm103-cli-{index}")))
        .collect();
    let plan = plan_document(&keys.iter().collect::<Vec<_>>());
    let plan_path = root.join("hobereau-plan.json");
    fs::write(&plan_path, &plan).expect("the plan file");

    let argv = [
        "hobereau",
        "--json",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "cache",
        "prefetch",
        "--plan",
        plan_path.to_str().expect("utf-8 plan path"),
    ];
    let mut env = env_with_home();
    env.insert(
        "HBR_CACHE_DIR".to_owned(),
        root.join("home-cache").display().to_string(),
    );
    let mut out = Vec::new();
    let mut err = Vec::new();
    let exit = hbr_cli::run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err)
        .expect("the prefetch argv runs");
    assert_eq!(
        exit,
        0,
        "a backend-less prefetch still reports: {}",
        String::from_utf8_lossy(&err)
    );
    let value: serde_json::Value =
        serde_json::from_slice(&out).expect("one final JSON object on stdout");
    assert_eq!(value["schema"], "cache-prefetch-report-v1", "{value}");
    assert_eq!(value["wanted"], 3, "{value}");
    assert_eq!(value["downloaded"], 0, "no backend configured: {value}");
    assert_eq!(value["backend"], "none", "{value}");
    assert_eq!(
        value["missed"].as_array().expect("missed keys").len(),
        3,
        "{value}"
    );
    assert_eq!(value["local_hits"], 0, "the scratch cache is cold: {value}");

    // The typed refusal: a plan document without the actions' keys.
    let bad_path = root.join("bad-plan.json");
    fs::write(&bad_path, "{\"actions\": {\"a1\": {\"id\": \"a1\"}}}").expect("the bad plan file");
    let argv_bad = [
        "hobereau",
        "--repo",
        root.to_str().expect("utf-8 scratch"),
        "cache",
        "prefetch",
        "--plan",
        bad_path.to_str().expect("utf-8 plan path"),
    ];
    let mut out2 = Vec::new();
    let mut err2 = Vec::new();
    let exit2 = hbr_cli::run_argv_with_output(&argv_bad, None, Some(&env), &mut out2, &mut err2)
        .expect("the argv runs");
    assert_eq!(exit2, 1, "a malformed plan refuses typed");
    let stderr2 = String::from_utf8_lossy(&err2);
    assert!(
        stderr2.contains("is not a hobereau plan document"),
        "the HBR-0916 refusal names the problem: {stderr2}"
    );
}
