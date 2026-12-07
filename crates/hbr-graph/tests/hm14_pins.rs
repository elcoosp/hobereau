//! HM-14 acceptance pins (milestones/HM-14.md), each quoted verbatim in a
//! comment above the test that encodes it (ARCHITECTURE testing-tiers
//! convention), plus one test per HM-14 scope bullet that has no pin: the
//! manifest LRU bound, the concrete-key store target, and the
//! declared-depfile contract (a lying tool cannot poison the cache).

use std::path::PathBuf;
use std::str::FromStr;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use hbr_cas::{ActionCache, ActionKey, ArgToken, CasStore, Domain, Get, KeyBuilder, KeyPreimage};
use hbr_events::{BuildId, Journal};
use hbr_fs::{Digest, PathToken};
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CacheProvider, CasCache,
    DepfileParser, DiscoveryConfig, ExecCtx, ManifestStore, ResolvedKey, RunReport, Scheduler,
};
use proptest::prelude::*;

fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-graph-hm14-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// A fake worktree: two sources, two headers, and a fake SDK tree.
struct Workspace {
    root: PathBuf,
}

impl Workspace {
    fn new(label: &str) -> Self {
        let root = scratch(label);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        std::fs::create_dir_all(root.join("include")).expect("include dir");
        std::fs::create_dir_all(root.join("sdk/usr/include")).expect("sdk dir");
        std::fs::write(root.join("src/foo.c"), b"foo source v1").expect("foo.c");
        std::fs::write(root.join("src/bar.c"), b"bar source v1").expect("bar.c");
        std::fs::write(root.join("include/common.h"), b"common v1").expect("common.h");
        std::fs::write(root.join("include/only-foo.h"), b"only foo v1").expect("only-foo.h");
        std::fs::write(root.join("sdk/usr/include/assert.h"), b"assert v1").expect("assert.h");
        Workspace { root }
    }

    fn config(&self, paranoid: bool) -> DiscoveryConfig {
        DiscoveryConfig {
            repo_root: self.root.clone(),
            sdk_root: Some(self.root.join("sdk")),
            toolchain_root: None,
            paranoid,
        }
    }
}

/// The declared-input preimage behind a fake compile action (the same
/// construction `FakeCompile` uses, exposed for direct provider calls).
fn preimage_for(ws: &Workspace, source: &str, sdk_fingerprint: &str) -> KeyPreimage {
    let source_digest =
        Digest::of_file(&ws.root.join("src").join(source)).expect("source readable");
    KeyBuilder::new(Domain::Clang)
        .toolchain_fingerprint("hm14-test-toolchain")
        .sdk_fingerprint(sdk_fingerprint)
        .arg(ArgToken::lit("clang"))
        .arg(ArgToken::Path(
            PathToken::new(format!("src/{source}")).expect("token"),
        ))
        .input(
            PathToken::new(format!("src/{source}")).expect("token"),
            source_digest,
        )
        .build()
}

/// A fake compile action: declared input is its `.c` file, exposes its
/// preimage (HM-14 two-level participation) and, on success, writes the
/// depfile text it was constructed with into the build scratch. `%` in the
/// depfile text is replaced with the workspace root, so SDK includes can be
/// spelled as absolute paths the rewriter must map onto the `@sdk/`
/// namespace.
struct FakeCompile {
    id: ActionId,
    preimage: KeyPreimage,
    depfile: Option<(PathToken, String)>,
    runs: Arc<AtomicUsize>,
}

impl FakeCompile {
    fn new(id: &str, ws: &Workspace, source: &str, depfile: Option<&str>) -> Self {
        FakeCompile {
            id: ActionId::new(id).expect("valid id"),
            preimage: preimage_for(ws, source, "hm14-test-sdk"),
            depfile: depfile.map(|text| {
                (
                    PathToken::new(format!("{id}.d")).expect("token"),
                    text.replace('%', &ws.root.to_string_lossy()),
                )
            }),
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// The SDK-referencing depfile text.
    fn sdk_depfile() -> &'static str {
        "build/foo.o: %/sdk/usr/include/assert.h\n"
    }
}

impl Action for FakeCompile {
    fn id(&self) -> ActionId {
        self.id.clone()
    }

    fn kind(&self) -> ActionKind {
        ActionKind::Compile
    }

    fn key(&self) -> ActionKey {
        ActionKey::of(&self.preimage)
    }

    /// HM-14: the preimage behind `key()`, so the provider can extend the
    /// declared-input preimage with verified discovered inputs.
    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.preimage.clone())
    }

    /// HM-14: the depfile this action writes into its scratch dir.
    fn depfile(&self) -> Option<PathToken> {
        self.depfile.as_ref().map(|(token, _text)| token.clone())
    }

    fn deps(&self) -> &[ActionId] {
        &[]
    }

    fn run(&self, ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        if let Some((token, text)) = &self.depfile {
            std::fs::write(ctx.scratch_dir.join(token.as_path()), text)
                .expect("depfile is writable");
        }
        Ok(ActionOutput {
            payload: format!("{} output", self.id).into_bytes(),
        })
    }
}

use hbr_diag::Diagnostic;

/// A double that declares a depfile but whose `run` never writes it: the
/// lying tool of the cache-poisoning test.
struct LyingCompile {
    inner: FakeCompile,
}

impl Action for LyingCompile {
    fn id(&self) -> ActionId {
        self.inner.id()
    }
    fn kind(&self) -> ActionKind {
        self.inner.kind()
    }
    fn key(&self) -> ActionKey {
        self.inner.key()
    }
    fn preimage(&self) -> Option<KeyPreimage> {
        Some(self.inner.preimage.clone())
    }
    /// Declares the depfile, but `run` below never writes it.
    fn depfile(&self) -> Option<PathToken> {
        PathToken::new("tu.d").ok()
    }
    fn deps(&self) -> &[ActionId] {
        self.inner.deps()
    }
    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.inner.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput {
            payload: b"lied".to_vec(),
        })
    }
}

struct Fixture {
    cache_dir: PathBuf,
    cas: Arc<CasStore>,
    journal: Arc<Journal>,
    config: DiscoveryConfig,
}

fn fixture(label: &str, ws: &Workspace, paranoid: bool) -> Fixture {
    let cache_dir = scratch(label);
    let cas = Arc::new(CasStore::open(&cache_dir).expect("store opens"));
    let journal = Arc::new(
        Journal::open(&cache_dir, &BuildId::parse("hm14-test").expect("id")).expect("journal"),
    );
    Fixture {
        cache_dir,
        cas,
        journal,
        config: ws.config(paranoid),
    }
}

fn provider(fx: &Fixture) -> Arc<CasCache> {
    Arc::new(
        CasCache::new(
            Arc::clone(&fx.cas),
            ActionCache::open(&fx.cache_dir).expect("action cache opens"),
        )
        .with_discovery(&fx.cache_dir, fx.config.clone())
        .expect("manifest store opens"),
    )
}

fn run(fx: &Fixture, actions: Vec<Arc<dyn Action>>, build_id: &str) -> RunReport {
    let mut graph = ActionGraph::new();
    for action in actions {
        graph.add(action).expect("added");
    }
    let runtime = tokio::runtime::Runtime::new().expect("runtime");
    runtime
        .block_on(
            Scheduler::new(
                Arc::new(graph),
                provider(fx),
                Arc::clone(&fx.journal),
                2,
                BuildId::parse(build_id).expect("id"),
                &fx.cache_dir,
            )
            .run(),
        )
        .expect("run completes")
}

// HM-14 A1: "A header edit invalidates exactly the dependent translation
// units' keys and no others (fake-tool test)."
#[test]
fn a1_header_edit_invalidates_exactly_the_dependent_translation_units() {
    let ws = Workspace::new("a1");
    let fx = fixture("a1", &ws, false);
    let foo_dep = "build/foo.o: %/src/foo.c %/include/common.h %/include/only-foo.h\n";
    let bar_dep = "build/bar.o: %/src/bar.c\n";
    let foo = FakeCompile::new("foo", &ws, "foo.c", Some(foo_dep));
    let bar = FakeCompile::new("bar", &ws, "bar.c", Some(bar_dep));
    let (foo_runs, bar_runs) = (Arc::clone(&foo.runs), Arc::clone(&bar.runs));

    let first = run(&fx, vec![Arc::new(foo), Arc::new(bar)], "a1-first");
    assert_eq!(first.ran, 2, "the first build runs both actions");
    assert_eq!(first.cached, 0);
    assert!(first.is_success());

    // The header edit: only foo's depfile discovered it.
    std::fs::write(ws.root.join("include/common.h"), b"common v2").expect("edit");

    let mut foo = FakeCompile::new("foo", &ws, "foo.c", Some(foo_dep));
    foo.runs = Arc::clone(&foo_runs);
    let mut bar = FakeCompile::new("bar", &ws, "bar.c", Some(bar_dep));
    bar.runs = Arc::clone(&bar_runs);
    let second = run(&fx, vec![Arc::new(foo), Arc::new(bar)], "a1-second");
    assert_eq!(
        foo_runs.load(Ordering::SeqCst),
        2,
        "A1: the dependent TU re-runs"
    );
    assert_eq!(
        bar_runs.load(Ordering::SeqCst),
        1,
        "A1: the unrelated TU's key is unchanged and stays cached"
    );
    assert_eq!(second.ran, 1);
    assert_eq!(second.cached, 1, "bar is served from the manifest level");
    assert!(second.is_success());
}

// HM-14 A2: "SDK and toolchain paths in depfiles are keyed by the
// SDK/toolchain fingerprint, not per-file hashes, unless --paranoid."
#[test]
fn a2_sdk_paths_key_by_fingerprint_not_per_file_hashes() {
    let ws = Workspace::new("a2");
    let fx = fixture("a2", &ws, false);
    let dep = FakeCompile::sdk_depfile();
    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let runs = Arc::clone(&action.runs);

    let first = run(&fx, vec![Arc::new(action)], "a2-first");
    assert_eq!(first.ran, 1, "the first build runs");

    // The SDK header's content changes while the SDK fingerprint stays.
    std::fs::write(ws.root.join("sdk/usr/include/assert.h"), b"assert v2").expect("edit");

    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let second = run(&fx, vec![Arc::new(action)], "a2-second");
    assert_eq!(
        second.cached, 1,
        "A2: the fingerprint keys @sdk, not the file hash"
    );
    assert_eq!(runs.load(Ordering::SeqCst), 1, "A2: the TU stays cached");

    // The manifest records the @sdk token; changing the SDK fingerprint in
    // the preimage invalidates the manifest (the key derivation changes).
    let prekey = preimage_for(&ws, "foo.c", "hm14-test-sdk").key();
    let manifest = ManifestStore::with_bound(&fx.cache_dir, 16)
        .expect("opens")
        .get(&prekey);
    assert_eq!(manifest.len(), 1, "the manifest is recorded");
    assert!(
        manifest[0].inputs.iter().any(|input| input.token.is_sdk()),
        "the SDK dependency is recorded under the @sdk namespace: {:?}",
        manifest[0]
            .inputs
            .iter()
            .map(|input| input.token.to_string())
            .collect::<Vec<_>>()
    );
    let other = preimage_for(&ws, "foo.c", "hm14-test-sdk-v2");
    assert_ne!(
        hbr_graph::fingerprint_digest("hm14-test-sdk"),
        hbr_graph::fingerprint_digest("hm14-test-sdk-v2"),
        "different fingerprints verify differently"
    );
    let resolved = provider(&fx).resolve(&prekey, &other);
    assert!(
        matches!(resolved, ResolvedKey::Miss),
        "A2: a changed fingerprint is a miss (the manifest no longer verifies)"
    );
    let same = preimage_for(&ws, "foo.c", "hm14-test-sdk");
    let resolved = provider(&fx).resolve(&prekey, &same);
    assert!(
        matches!(resolved, ResolvedKey::Hit(_)),
        "A2: the unchanged fingerprint verifies to a hit"
    );
}

// HM-14 A2 (paranoid half): with --paranoid the SDK file is keyed by its
// per-file hash, so a content change is a miss.
#[test]
fn a2_paranoid_keys_sdk_files_by_content() {
    let ws = Workspace::new("a2-paranoid");
    let fx = fixture("a2-paranoid", &ws, true);
    let dep = FakeCompile::sdk_depfile();
    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let first = run(&fx, vec![Arc::new(action)], "a2p-first");
    assert_eq!(first.ran, 1);

    std::fs::write(ws.root.join("sdk/usr/include/assert.h"), b"assert v2").expect("edit");

    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let second = run(&fx, vec![Arc::new(action)], "a2p-second");
    assert_eq!(second.ran, 1, "A2: --paranoid re-hashes the SDK file");
    assert_eq!(second.cached, 0, "A2: the per-file hash changed, so a miss");
}

// HM-14 A3: "A manifest naming a deleted file is a miss, not an error."
#[test]
fn a3_manifest_naming_a_deleted_file_is_a_miss_not_an_error() {
    let ws = Workspace::new("a3");
    let fx = fixture("a3", &ws, false);
    let dep = "build/foo.o: %/src/foo.c %/include/common.h\n";
    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let first = run(&fx, vec![Arc::new(action)], "a3-first");
    assert!(first.is_success());

    std::fs::remove_file(ws.root.join("include/common.h")).expect("delete");

    // A real tool stops listing a file it can no longer read; the pin under
    // test is the verify side: the stored manifest names the deleted file,
    // so the lookup is a miss, never an error.
    let action = FakeCompile::new("tu", &ws, "foo.c", Some("build/foo.o: %/src/foo.c\n"));
    let second = run(&fx, vec![Arc::new(action)], "a3-second");
    assert!(
        second.is_success(),
        "A3: the deleted file is a miss, never an error: {:?}",
        second.diagnostics
    );
    assert_eq!(second.ran, 1, "the action re-runs");
    assert_eq!(second.failed, 0);
}

// HM-14 A4: "Depfile parsing is total: malformed input is a diagnostic,
// never a panic (proptest)."
proptest! {
    #![proptest_config(proptest::test_runner::Config::with_cases(256))]
    #[test]
    fn a4_depfile_parsing_is_total(text in ".*") {
        let ws = Workspace::new("a4-proptest");
        let parser = DepfileParser::new(ws.config(false));
        // Total: every input yields Ok or a typed diagnostic, never a panic.
        let _ = parser.parse(&text);
    }
}

#[test]
fn a4_malformed_depfiles_are_diagnostics_with_registered_codes() {
    let ws = Workspace::new("a4-malformed");
    let parser = DepfileParser::new(ws.config(false));
    for malformed in ["", "no rule here\n", "   \n"] {
        let error = parser
            .parse(malformed)
            .expect_err("a depfile without rules is invalid");
        assert_eq!(error.diagnostic().code().to_string(), "HBR-0208");
    }
    let error = parser
        .parse("build/a.o: ../escape.c\n")
        .expect_err("'..' never normalizes");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0209");
    let error = parser
        .parse("build/a.o: /etc/passwd\n")
        .expect_err("an absolute path outside every root is unkeyable");
    assert_eq!(error.diagnostic().code().to_string(), "HBR-0209");
}

/// HM-14 scope: "Manifest storage bounded per key with LRU" — the store
/// keeps at most `bound` manifests per pre-key and evicts the oldest.
#[test]
fn manifest_store_is_lru_bounded_per_key() {
    let dir = scratch("lru");
    let store = ManifestStore::with_bound(&dir, 2).expect("opens");
    let prekey = KeyBuilder::new(Domain::Clang)
        .input(
            PathToken::new("src/foo.c").expect("token"),
            Digest::of_bytes(b"v"),
        )
        .build()
        .key();
    for index in 0..4 {
        let mut manifest = hbr_graph::DiscoveredManifest::new();
        manifest.result_key = format!("hbr:v1:clang:{}", format!("{index}").repeat(64));
        manifest
            .push(
                PathToken::new("src/foo.c").expect("token"),
                Digest::of_bytes(format!("v{index}").as_bytes()),
            )
            .expect("push");
        store.put(&prekey, &manifest).expect("put");
    }
    let manifests = store.get(&prekey);
    assert_eq!(manifests.len(), 2, "the bound holds");
    assert_eq!(
        manifests[0].result_key,
        format!("hbr:v1:clang:{}", "3".repeat(64)),
        "the most recent manifest is consulted first"
    );
    assert_eq!(
        manifests[1].result_key,
        format!("hbr:v1:clang:{}", "2".repeat(64)),
        "the oldest manifests are evicted"
    );
}

/// HM-14 scope: after a run the outputs are stored under the concrete key
/// (pre-key extended with the verified discovered inputs), not the pre-key,
/// and the provider seam resolves the manifest back to that concrete key.
#[test]
fn outputs_land_under_the_concrete_key() {
    let ws = Workspace::new("concrete");
    let fx = fixture("concrete", &ws, false);
    let dep = "build/foo.o: %/src/foo.c %/include/common.h\n";
    let action = FakeCompile::new("tu", &ws, "foo.c", Some(dep));
    let prekey = action.key();
    let preimage = preimage_for(&ws, "foo.c", "hm14-test-sdk");
    let report = run(&fx, vec![Arc::new(action)], "concrete-build");
    assert_eq!(report.ran, 1);

    let store = ManifestStore::with_bound(&fx.cache_dir, 16).expect("opens");
    let manifest = store.get(&prekey);
    assert_eq!(manifest.len(), 1, "the manifest is recorded");
    let concrete =
        ActionKey::from_str(manifest[0].result_key.as_str()).expect("the result key parses");
    assert_ne!(concrete, prekey, "discovered inputs extend the key");
    assert!(
        matches!(fx.cas.get(&concrete), Ok(Get::Hit(_))),
        "the outputs are stored under the concrete key"
    );
    assert!(
        matches!(fx.cas.get(&prekey), Ok(Get::Miss)),
        "the pre-key itself holds no payload"
    );
    let resolved = provider(&fx).resolve(&prekey, &preimage);
    assert_eq!(
        resolved,
        ResolvedKey::Hit(concrete.clone()),
        "the manifest level resolves back to the concrete key"
    );
}

/// HM-14 scope: a lying tool that declares a depfile but never writes it
/// cannot poison the cache — nothing is stored under any key, the run
/// carries an HBR-0208 diagnostic note, and the next build re-runs.
#[test]
fn a_declared_but_missing_depfile_skips_caching_with_a_note() {
    let ws = Workspace::new("lying");
    let fx = fixture("lying", &ws, false);
    let inner = FakeCompile::new("tu", &ws, "foo.c", Some("build/foo.o: %/src/foo.c\n"));
    let prekey = inner.key();
    let runs = Arc::clone(&inner.runs);
    let lying = LyingCompile { inner };

    let first = run(&fx, vec![Arc::new(lying)], "lying-first");
    assert_eq!(first.ran, 1, "the action itself ran");
    assert_eq!(
        first.diagnostics.len(),
        1,
        "the depfile contract violation is a note"
    );
    assert_eq!(
        first.diagnostics[0].code().to_string(),
        "HBR-0208",
        "the note carries the depfile diagnostic code"
    );
    assert!(
        matches!(fx.cas.get(&prekey), Ok(Get::Miss)),
        "nothing is stored under the pre-key"
    );
    drop(runs);

    let inner = FakeCompile::new("tu", &ws, "foo.c", Some("build/foo.o: %/src/foo.c\n"));
    let runs = Arc::clone(&inner.runs);
    let lying = LyingCompile { inner };
    let second = run(&fx, vec![Arc::new(lying)], "lying-second");
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the next build re-runs: no stale entry was poisoned"
    );
    assert_eq!(second.cached, 0);
}
