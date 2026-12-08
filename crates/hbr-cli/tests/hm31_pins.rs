//! HM-31 acceptance pins and scope suite (`milestones/HM-31.md`), the
//! pins quoted verbatim in the comments above their tests (A.12: every
//! pin quoted above its test). The pins run the REAL CLI surface —
//! `run_argv_with_output` parses argv, maps the A.11 exit codes and
//! enforces the one-final-JSON contract — with the §5.4 fake tools, so
//! every command is provable on Linux without Xcode. The scope tests
//! (graph renders and their golden, the diff artifact forms, the why
//! query forms, the explain lookup) live in this file too, so the file's
//! fixtures serve one test target.
//!
//! Plan pins:
//! - A1: "verify proves cross-root byte identity of the final binary (R0)."
//! - A2: "why names the first changed input token and both digests for a rebuilt action."
//! - A3: "diff between two Mach-O files reports the differing load command or section by name."
//! - A4: "verify returns exit 1 and lists differing targets when a non-deterministic fake tool is injected."

#![deny(missing_docs)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cas::{
    ActionCache, ActionKey, ArgToken, CasStore, Digest, Domain, KeyBuilder, KeyPreimage,
};
use hbr_diag::Diagnostic;
use hbr_events::BuildId;
use hbr_exec::ToolDriver;
use hbr_fixtures::{golden_check_str, macho_object};
use hbr_fs::PathToken;
use hbr_graph::{
    Action, ActionGraph, ActionId, ActionKind, ActionOutput, CasCache, DiscoveryConfig, ExecCtx,
    OutputSlot, Scheduler, StateStore,
};

/// The 64-bit little-endian Mach-O magic (`MH_MAGIC_64`).
const MAGIC64: u32 = 0xFEED_FACF;
/// `cputype` for `arm64` (the phase-1 target) and `filetype` for
/// `MH_OBJECT`, mirroring the hbr-fixtures builder.
const CPU_TYPE_ARM64: u32 = 0x0100_000C;
const FILETYPE_OBJECT: u32 = 1;
/// `cmd` for `LC_SEGMENT_64` and `LC_SYMTAB`.
const LC_SEGMENT_64: u32 = 0x19;
const LC_SYMTAB: u32 = 0x2;
/// `n_type` for an external, defined-in-section symbol (`N_EXT | N_SECT`).
const N_TYPE_EXT_SECT: u8 = 0x0F;

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(out: &mut Vec<u8>, value: u64) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_fixed_name(out: &mut Vec<u8>, name: &str) {
    out.extend_from_slice(name.as_bytes());
    out.resize(out.len() + 16usize.saturating_sub(name.len()), 0);
}

/// Builds a deterministic 64-bit arm64 Mach-O object with one
/// `LC_SEGMENT_64` per `(segname, sectname, payload)` triple and an
/// optional `LC_SYMTAB` carrying `symbols` as external names — the rich
/// shapes the HM-31 differ pins parse (two segments; named symbols). Two
/// calls with the same arguments are byte-identical.
///
/// # Panics
///
/// Panics when a payload exceeds the 32-bit file-offset space of the
/// fixture layout (fixture-sized payloads only, like the hbr-fixtures
/// builder).
#[must_use]
fn macho_rich_object(sections: &[(&str, &str, &[u8])], symbols: &[&str]) -> Vec<u8> {
    const HEADER_SIZE: u32 = 32;
    const SEGMENT_SIZE: u32 = 72;
    const SECTION_SIZE: u32 = 80;
    const SYMTAB_SIZE: u32 = 24;
    const NLIST_SIZE: u32 = 16;

    // One segment command per section (each LC_SEGMENT_64 carries exactly
    // one section_64 in this fixture shape).
    let segment_cmds = (SEGMENT_SIZE + SECTION_SIZE) * u32::try_from(sections.len()).expect("fits");
    let symtab_cmd = if symbols.is_empty() { 0 } else { SYMTAB_SIZE };
    let ncmds = u32::try_from(sections.len()).expect("fits") + u32::from(!symbols.is_empty());
    let sizeofcmds = segment_cmds + symtab_cmd;
    let payloads_len: u32 = sections
        .iter()
        .map(|(_, _, payload)| u32::try_from(payload.len()).expect("fits"))
        .sum();
    let payload_base = HEADER_SIZE + sizeofcmds;
    let symoff = payload_base + payloads_len;
    let stroff = symoff + NLIST_SIZE * u32::try_from(symbols.len()).expect("fits");
    // The string table: a leading NUL, one NUL-terminated name per symbol.
    let mut strtab: Vec<u8> = Vec::new();
    let mut name_offsets: Vec<u32> = Vec::with_capacity(symbols.len());
    strtab.push(0);
    for name in symbols {
        name_offsets.push(u32::try_from(strtab.len()).expect("fits"));
        strtab.extend_from_slice(name.as_bytes());
        strtab.push(0);
    }
    let strsize = u32::try_from(strtab.len()).expect("fits");

    let mut out = Vec::new();
    // mach_header_64
    push_u32(&mut out, MAGIC64);
    push_u32(&mut out, CPU_TYPE_ARM64);
    push_u32(&mut out, 0); // cpusubtype
    push_u32(&mut out, FILETYPE_OBJECT);
    push_u32(&mut out, ncmds);
    push_u32(&mut out, sizeofcmds);
    push_u32(&mut out, 0); // flags
    push_u32(&mut out, 0); // reserved
    // LC_SEGMENT_64 per section, one section each — the COMMANDS first,
    // contiguously, then the payloads at their declared offsets.
    for (segname, sectname, payload) in sections {
        let section_len = u32::try_from(payload.len()).expect("fits");
        let payload_offset = payload_offset_of(segname, sectname, sections, payload_base);
        push_u32(&mut out, LC_SEGMENT_64);
        push_u32(&mut out, SEGMENT_SIZE + SECTION_SIZE);
        push_fixed_name(&mut out, segname);
        push_u64(&mut out, 0); // vmaddr
        push_u64(&mut out, u64::from(section_len)); // vmsize
        push_u64(&mut out, u64::from(payload_offset)); // fileoff
        push_u64(&mut out, u64::from(section_len)); // filesize
        push_u32(&mut out, 5); // maxprot r-x
        push_u32(&mut out, 5); // initprot r-x
        push_u32(&mut out, 1); // nsects
        push_u32(&mut out, 0); // flags
        // section_64
        push_fixed_name(&mut out, sectname);
        push_fixed_name(&mut out, segname);
        push_u64(&mut out, 0); // addr
        push_u64(&mut out, u64::from(section_len)); // size
        push_u32(&mut out, payload_offset); // offset
        push_u32(&mut out, 0); // align
        push_u32(&mut out, 0); // reloff
        push_u32(&mut out, 0); // nreloc
        push_u32(&mut out, 0); // flags
        push_u32(&mut out, 0); // reserved1
        push_u32(&mut out, 0); // reserved2
        push_u32(&mut out, 0); // reserved3
    }
    // LC_SYMTAB rides the command table (before the payloads).
    if !symbols.is_empty() {
        push_u32(&mut out, LC_SYMTAB);
        push_u32(&mut out, SYMTAB_SIZE);
        push_u32(&mut out, symoff);
        push_u32(&mut out, u32::try_from(symbols.len()).expect("fits"));
        push_u32(&mut out, stroff);
        push_u32(&mut out, strsize);
    }
    // The section payloads, at the offsets the commands declare.
    for (_, _, payload) in sections {
        out.extend_from_slice(payload);
    }
    // The nlist_64 entries and the string table, after the payloads.
    if !symbols.is_empty() {
        for offset in name_offsets {
            push_u32(&mut out, offset); // n_strx
            out.push(N_TYPE_EXT_SECT); // n_type
            out.push(1); // n_sect
            out.extend_from_slice(&0u16.to_le_bytes()); // n_desc
            push_u64(&mut out, 0); // n_value
        }
        out.extend_from_slice(&strtab);
    }
    out
}

/// The file offset of one section's payload: `payload_base` plus the
/// total length of the payloads declared before it (sections carry their
/// payloads contiguously after the command table).
fn payload_offset_of(
    segname: &str,
    sectname: &str,
    sections: &[(&str, &str, &[u8])],
    payload_base: u32,
) -> u32 {
    let mut offset = payload_base;
    for (candidate_seg, candidate_sect, payload) in sections {
        if *candidate_seg == segname && *candidate_sect == sectname {
            return offset;
        }
        offset += u32::try_from(payload.len()).expect("fits");
    }
    offset
}

/// The two-segment fixture: `__TEXT,__text` plus a `__DATA,__data`
/// section — one more load command than the plain fixture, so the differ
/// must name the added `LC_SEGMENT_64`.
///
/// # Panics
///
/// Same as [`macho_rich_object`].
#[must_use]
fn macho_two_segment_object(text: &[u8], data: &[u8]) -> Vec<u8> {
    macho_rich_object(
        &[("__TEXT", "__text", text), ("__DATA", "__data", data)],
        &[],
    )
}

/// The symbol-table fixture: one `__TEXT,__text` section plus an
/// `LC_SYMTAB` carrying `symbols` as external names — the shape the
/// `object` crate's reader walks for the symbol comparison.
///
/// # Panics
///
/// Same as [`macho_rich_object`].
#[must_use]
fn macho_object_with_symbols(text: &[u8], symbols: &[&str]) -> Vec<u8> {
    macho_rich_object(&[("__TEXT", "__text", text)], symbols)
}

/// The A.11 env contract the CLI tests inject: `HBR_DEVELOPER_DIR` (the
/// probe) and `HBR_CACHE_DIR` (the per-root cache).
fn dev_env(developer_dir: &Path, cache_dir: &Path) -> std::collections::BTreeMap<String, String> {
    std::collections::BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}

/// The A4 injected fake tool: a [`ToolDriver`] whose LINK output varies
/// per invocation (the non-determinism verify exists to catch). Every
/// non-link invocation rides the inner
/// [`FakeDriver`](hbr_fixtures::FakeDriver) unchanged; a link invocation
/// (argv[0] == the fake developer dir's `ld`) additionally rewrites the
/// linked binary with counter-derived bytes, so two builds of the same
/// inputs at different roots produce different binaries.
struct FlakyLinkDriver {
    inner: Arc<hbr_fixtures::FakeDriver>,
    ld: String,
    binary_rel: &'static str,
    counter: AtomicU64,
}

impl FlakyLinkDriver {
    /// Wraps `inner`; `ld` is the argv[0] the link invocations carry and
    /// `binary_rel` the repo-relative file the link creates.
    fn new(inner: Arc<hbr_fixtures::FakeDriver>, ld: &Path, binary_rel: &'static str) -> Self {
        FlakyLinkDriver {
            inner,
            ld: ld.display().to_string(),
            binary_rel,
            counter: AtomicU64::new(0),
        }
    }
}

impl ToolDriver for FlakyLinkDriver {
    fn run(&self, req: &hbr_exec::ToolRequest) -> Result<hbr_exec::ToolResponse, Diagnostic> {
        let response = self.inner.run(req)?;
        if req.argv.first().map(String::as_str) == Some(self.ld.as_str()) {
            let sequence = self.counter.fetch_add(1, Ordering::Relaxed);
            let bytes =
                macho_object(format!("flaky linked binary {sequence}").as_bytes()).expect("fits");
            let target = req.cwd.join(self.binary_rel);
            std::fs::write(target, bytes).expect("the flaky link output is writable");
        }
        Ok(response)
    }
}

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

/// HM-31 A1: "verify proves cross-root byte identity of the final binary (R0)."
#[test]
fn r0_verify_proves_cross_root_byte_identity_of_the_final_binary() {
    let root = scratch("hm31-a1");
    let developer_dir = fake_developer_dir("hm31-a1-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let invocations_before = fake.invocations().len();

    let (code, out, err) = cli.run(&["verify"]);
    assert_eq!(
        code,
        0,
        "a reproducible verify exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "verify");

    assert_eq!(report["command"], "verify");
    assert_eq!(
        report["reproducible"], true,
        "the fake tools are deterministic: {report}"
    );
    assert_eq!(
        report["differing"].as_array().map(Vec::len),
        Some(0),
        "no target differs: {report}"
    );

    // The mirror is a scratch checkout at a DIFFERENT path, and the mirror
    // build really ran (its cache is cold — the tools re-ran, not a
    // cache replay).
    let mirror = report["mirror"].as_str().expect("mirror path");
    assert_ne!(
        Path::new(mirror),
        root.as_path(),
        "the mirror is a different path"
    );
    assert!(
        fake.invocations().len() > invocations_before,
        "the mirror build re-runs the tools on a cold cache"
    );

    // The final binary is byte-identical in both checkout roots — the R0
    // claim, read off the real files on disk.
    let targets = report["targets"].as_array().expect("targets");
    assert_eq!(targets.len(), 1, "the demo app's one application target");
    assert_eq!(targets[0]["name"], "HelloApp");
    assert_eq!(targets[0]["digest"], targets[0]["mirror_digest"]);
    assert_eq!(targets[0]["digest"].as_str().expect("digest").len(), 64);
    let binary_a = std::fs::read(root.join("build/bin/HelloApp")).expect("root binary");
    let binary_b =
        std::fs::read(Path::new(mirror).join("build/bin/HelloApp")).expect("mirror binary");
    assert_eq!(
        binary_a, binary_b,
        "cross-root byte identity of the final binary"
    );
}

/// HM-31 A2: "why names the first changed input token and both digests for a rebuilt action."
///
/// The rebuilt action runs through the REAL scheduler (hbr-graph), the
/// REAL journal format (ADR-0007) and the REAL per-repo state
/// (`.hobereau/state`), in the exact layout the `why` command reads.
/// The action is two-level (it exposes its input preimage), the only
/// shape whose rebuild reason is `input_changed`: the production compile
/// actions are still single-level (the HM-14 machinery is in place, the
/// adoption is compile-milestone work), so this is the same harness the
/// HM-15 pins use — the pin's `why` half is the real CLI surface.
#[test]
fn why_names_the_first_changed_input_token_and_both_digests_for_a_rebuilt_action() {
    let root = scratch("hm31-a2");
    let developer_dir = fake_developer_dir("hm31-a2-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cache_dir = root.join("cache");

    // Build 1: the two-level action runs (first build), the state stores
    // its declared input digests.
    let source = root.join("Sources/HelloApp/Hello.swift");
    let action = TwoLevelAction::new("clang:Sources/HelloApp/Hello.swift", &root);
    let first_runs = Arc::clone(&action.runs);
    let driver: Arc<dyn ToolDriver> = Arc::clone(&fake) as Arc<dyn ToolDriver>;
    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        vec![Arc::new(action) as Arc<dyn Action>],
        "hm31-a2-b1",
    );
    assert_eq!(
        first_runs.load(Ordering::SeqCst),
        1,
        "the first build runs the action"
    );

    // The rebuild: the source changes, the preimage's input digest moves,
    // the scheduler derives input_changed and journals it.
    let text = std::fs::read_to_string(&source).expect("the source is readable");
    std::fs::write(&source, format!("{text}\n// changed\n")).expect("the source is writable");
    let rebuilt = TwoLevelAction::new("clang:Sources/HelloApp/Hello.swift", &root);
    let rebuild_runs = Arc::clone(&rebuilt.runs);
    run_scheduler_build(
        &cache_dir,
        &root,
        &driver,
        vec![Arc::new(rebuilt) as Arc<dyn Action>],
        "hm31-a2-b2",
    );
    assert_eq!(
        rebuild_runs.load(Ordering::SeqCst),
        1,
        "the changed input rebuilds"
    );

    // The real CLI surface: `hobereau why <action> --json` reads the
    // journals and the state and names the token and both digests.
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    let query = "clang:Sources/HelloApp/Hello.swift";
    let (code, out, err) = cli.run(&["why", query]);
    assert_eq!(
        code,
        0,
        "why exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "why");
    assert_eq!(report["command"], "why");
    assert_eq!(report["query"], query);

    let actions = report["actions"].as_array().expect("actions");
    assert!(
        !actions.is_empty(),
        "the query matches the rebuilt action: {report}"
    );
    let node = actions
        .iter()
        .find(|node| node["action"] == query)
        .expect("the rebuilt action is in the chain");
    let reason = &node["reason"];
    assert_eq!(
        reason["kind"], "input_changed",
        "the rebuilt action's reason is the input change: {report}"
    );
    let token = reason["token"].as_str().expect("token");
    let old = reason["old_digest"].as_str().expect("old digest");
    let new = reason["new_digest"].as_str().expect("new digest");
    assert_eq!(
        token, "@repo/Sources/HelloApp/Hello.swift",
        "the changed input token"
    );
    assert_eq!(old.len(), 64, "the previous digest is a BLAKE3 hex");
    assert_eq!(new.len(), 64, "the current digest is a BLAKE3 hex");
    assert_ne!(old, new, "both digests, and they differ");
}

/// The two-level rebuild fixture action (the HM-15 pins' Producer shape):
/// its preimage declares `Sources/HelloApp/Hello.swift` with its current
/// content digest, so a source edit moves the pre-key and the scheduler's
/// reason derivation sees the input change.
struct TwoLevelAction {
    id: ActionId,
    preimage: KeyPreimage,
    runs: Arc<AtomicUsize>,
}

impl TwoLevelAction {
    fn new(id: &str, root: &std::path::Path) -> Self {
        let source = root.join("Sources/HelloApp/Hello.swift");
        let digest = Digest::of_file(&source).expect("Hello.swift readable");
        let preimage = KeyBuilder::new(Domain::Clang)
            .toolchain_fingerprint("hm31-a2-toolchain")
            .sdk_fingerprint("hm31-a2-sdk")
            .arg(ArgToken::lit("clang"))
            .input(
                PathToken::new("Sources/HelloApp/Hello.swift").expect("token"),
                digest,
            )
            .build();
        TwoLevelAction {
            id: ActionId::new(id).expect("valid id"),
            preimage,
            runs: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl Action for TwoLevelAction {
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
        &[]
    }

    fn outputs(&self) -> Vec<OutputSlot> {
        vec![OutputSlot::new(0, "build/HelloApp/Hello.o").expect("slot")]
    }

    fn run(&self, _ctx: &ExecCtx) -> Result<ActionOutput, Diagnostic> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(ActionOutput {
            payload: b"hm31 two-level object".to_vec(),
        })
    }
}

/// One scheduler build over the REAL journal + state layout the CLI reads
/// (`<cache>/journals/<build-id>.ndjson`, `.hobereau/state/graph.v1`):
/// the hbr-graph scheduler, its `CasCache` provider and the per-repo state
/// store, exactly as `pipeline::run_scheduler` wires them.
fn run_scheduler_build(
    cache_dir: &std::path::Path,
    root: &std::path::Path,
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
    // The per-repo state the scheduler loads the previous records from
    // and rewrites at the end of the run (HM-15; `.hobereau/state`).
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
    // `why` command replays the file.
    drop(journal);
}

/// HM-31 A3: "diff between two Mach-O files reports the differing load command or section by name."
#[test]
fn diff_between_two_macho_files_reports_the_differing_load_command_or_section_by_name() {
    let root = scratch("hm31-a3");
    let developer_dir = fake_developer_dir("hm31-a3-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };

    // Two Mach-O objects whose __TEXT,__text payloads differ by content
    // only (same length): the section difference, by name.
    std::fs::create_dir_all(root.join("fixtures")).expect("fixtures dir");
    std::fs::write(
        root.join("fixtures/a.o"),
        macho_object(b"HelloApp linked binary v1").expect("fixture fits"),
    )
    .expect("fixture a");
    std::fs::write(
        root.join("fixtures/b.o"),
        macho_object(b"HelloApp linked binary v2").expect("fixture fits"),
    )
    .expect("fixture b");
    let (code, out, err) = cli.run(&["diff", "fixtures/a.o", "fixtures/b.o"]);
    assert_eq!(
        code,
        1,
        "a differing pair exits 1 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff");
    assert_eq!(report["command"], "diff");
    assert_eq!(report["identical"], false);
    let differences = report["differences"].as_array().expect("differences");
    assert!(
        differences
            .iter()
            .any(|entry| entry["kind"] == "section" && entry["location"] == "__TEXT,__text"),
        "the differing section is reported by name: {differences:?}"
    );

    // A second LC_SEGMENT_64 (__DATA,__data) added on one side: the load
    // command difference, by name.
    std::fs::write(
        root.join("fixtures/two.o"),
        macho_two_segment_object(b"HelloApp linked binary v1", b"data"),
    )
    .expect("fixture two");
    let (code, out, err) = cli.run(&["diff", "fixtures/a.o", "fixtures/two.o"]);
    assert_eq!(
        code,
        1,
        "a differing pair exits 1 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff-two");
    let differences = report["differences"].as_array().expect("differences");
    assert!(
        differences
            .iter()
            .any(|entry| entry["kind"] == "load_command" && entry["location"] == "LC_SEGMENT_64"),
        "the added load command is reported by name: {differences:?}"
    );
}

/// HM-31 A4: "verify returns exit 1 and lists differing targets when a non-deterministic fake tool is injected."
#[test]
fn r0_verify_returns_exit_1_and_lists_differing_targets_when_a_non_deterministic_fake_tool_is_injected()
 {
    let root = scratch("hm31-a4");
    let developer_dir = fake_developer_dir("hm31-a4-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let flaky = Arc::new(FlakyLinkDriver::new(
        Arc::clone(&fake),
        &ld_path(&developer_dir),
        "build/bin/HelloApp",
    ));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&flaky) as Arc<dyn ToolDriver>,
    };

    let (code, out, err) = cli.run(&["verify"]);
    assert_eq!(
        code,
        1,
        "verify exits 1 on the injected non-determinism (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "verify");
    assert_eq!(report["command"], "verify");
    assert_eq!(
        report["reproducible"], false,
        "the flaky link flips the digest: {report}"
    );
    let differing = report["differing"].as_array().expect("differing");
    assert_eq!(
        differing
            .iter()
            .filter_map(serde_json::Value::as_str)
            .collect::<Vec<_>>(),
        vec!["HelloApp"],
        "the differing targets are listed: {report}"
    );
    let targets = report["targets"].as_array().expect("targets");
    let target = targets
        .iter()
        .find(|target| target["name"] == "HelloApp")
        .expect("the target entry");
    assert_ne!(
        target["digest"], target["mirror_digest"],
        "the two roots' binary digests disagree"
    );
}

/// The graph renders (json, dot, mermaid) are deterministic across runs,
/// name their format, invoke zero tools (plan-side) and pin the mermaid
/// render with a golden (the T2 contract: deterministic renders are
/// golden-checked).
#[test]
fn graph_renders_are_deterministic_plan_side_and_golden_pinned() {
    let root = scratch("hm31-graph");
    let developer_dir = fake_developer_dir("hm31-graph-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };

    // Zero tool invocations: the graph is the plan-side action graph.
    let (code, out, err) = cli.run(&["graph", "--format", "mermaid"]);
    assert_eq!(
        code,
        0,
        "graph --format mermaid exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    assert_eq!(
        fake.invocations().len(),
        0,
        "the graph command never invokes a tool"
    );
    let report = one_object(&out, "graph mermaid");
    assert_eq!(report["command"], "graph");
    assert_eq!(report["format"], "mermaid");
    let mermaid = report["graph"].as_str().expect("mermaid render");
    assert!(
        mermaid.starts_with("flowchart TD\n"),
        "the mermaid render: {mermaid}"
    );
    assert!(
        mermaid.contains("\"swiftc:HelloApp<br/>compile\""),
        "nodes carry the real id: {mermaid}"
    );
    golden_check_str(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm31_graph_mermaid_v1.mmd"),
        mermaid,
    )
    .expect("the mermaid golden matches");

    // Deterministic across runs: the same command renders byte-identical
    // text twice.
    let (code_again, out_again, _) = cli.run(&["graph", "--format", "mermaid"]);
    assert_eq!(code_again, 0);
    let report_again = one_object(&out_again, "graph mermaid again");
    assert_eq!(
        report["graph"], report_again["graph"],
        "the render is deterministic"
    );

    // The dot render is the HM-12 plan_dot dump.
    let (code, out, _) = cli.run(&["graph", "--format", "dot"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "graph dot");
    assert_eq!(report["format"], "dot");
    let dot = report["graph"].as_str().expect("dot render");
    assert!(dot.starts_with("digraph plan"), "the dot render: {dot}");

    // The json render embeds the HM-12 plan dump as an object.
    let (code, out, _) = cli.run(&["graph"]);
    assert_eq!(code, 0, "the default format is json");
    let report = one_object(&out, "graph json");
    assert_eq!(report["format"], "json");
    let dump = &report["graph"];
    assert!(
        !dump["actions"].as_array().expect("actions").is_empty(),
        "the plan dump rides the json render: {dump}"
    );

    // An unknown format is a usage error (exit 2).
    let (code, _, _) = cli.run(&["graph", "--format", "svg"]);
    assert_eq!(code, 2, "an unknown --format is a usage error");
}

/// The Mach-O diff on an identical pair exits 0 with an empty difference
/// list (the diff(1) verdict mapping).
#[test]
fn diff_identical_macho_files_exit_zero() {
    let root = scratch("hm31-diff-same");
    let developer_dir = fake_developer_dir("hm31-diff-same-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    std::fs::create_dir_all(root.join("fixtures")).expect("fixtures dir");
    std::fs::write(
        root.join("fixtures/x.o"),
        macho_object(b"HelloApp linked binary v1").expect("fixture fits"),
    )
    .expect("fixture x");
    std::fs::write(
        root.join("fixtures/y.o"),
        macho_object(b"HelloApp linked binary v1").expect("fixture fits"),
    )
    .expect("fixture y");
    let (code, out, err) = cli.run(&["diff", "fixtures/x.o", "fixtures/y.o"]);
    assert_eq!(
        code,
        0,
        "an identical pair exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff same");
    assert_eq!(report["identical"], true);
    assert_eq!(report["differences"].as_array().map(Vec::len), Some(0));
}

/// The symbol comparison rides the `object` crate's reader: two
/// symbol-table fixtures with disjoint external names report each symbol
/// by name with its side.
#[test]
fn diff_reports_symbols_by_name_via_the_object_reader() {
    let root = scratch("hm31-diff-symbols");
    let developer_dir = fake_developer_dir("hm31-diff-symbols-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    std::fs::create_dir_all(root.join("fixtures")).expect("fixtures dir");
    std::fs::write(
        root.join("fixtures/sym-a.o"),
        macho_object_with_symbols(b"object with _hello", &["_hello"]),
    )
    .expect("fixture sym-a");
    std::fs::write(
        root.join("fixtures/sym-b.o"),
        macho_object_with_symbols(b"object with _world", &["_world"]),
    )
    .expect("fixture sym-b");
    let (code, out, err) = cli.run(&["diff", "fixtures/sym-a.o", "fixtures/sym-b.o"]);
    eprintln!("PROBE code={code} stderr={}", String::from_utf8_lossy(&err));
    assert_eq!(
        code,
        1,
        "a differing pair exits 1 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff symbols");
    let differences = report["differences"].as_array().expect("differences");
    assert!(
        differences.iter().any(|entry| entry["kind"] == "symbol"
            && entry["location"] == "_hello"
            && entry["detail"]
                .as_str()
                .expect("detail")
                .contains("sym-a.o")),
        "the symbol only in a is reported by name: {differences:?}"
    );
    assert!(
        differences
            .iter()
            .any(|entry| entry["kind"] == "symbol" && entry["location"] == "_world"),
        "the symbol only in b is reported by name: {differences:?}"
    );
}

/// The bundle (directory tree) diff reports `only_in_a`, `only_in_b` and
/// content differences at their tree-relative paths; identical trees
/// exit 0.
#[test]
fn diff_directory_trees_report_only_in_and_differ_entries() {
    let root = scratch("hm31-diff-bundles");
    let developer_dir = fake_developer_dir("hm31-diff-bundles-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };
    // Two app-shaped trees: b renames a file, edits one and adds another.
    for (name, info_plist, extra) in [
        ("A.app", "plist A", None),
        ("B.app", "plist B", Some("Contents/Resources/added.txt")),
    ] {
        let dir = root.join(name);
        std::fs::create_dir_all(dir.join("Contents/MacOS")).expect("app dir");
        std::fs::write(dir.join("Contents/Info.plist"), info_plist).expect("plist");
        std::fs::write(dir.join("Contents/MacOS/HelloApp"), b"binary").expect("binary");
        std::fs::write(dir.join("Contents/PkgInfo"), b"APPL????").expect("pkginfo");
        if let Some(relative) = extra {
            std::fs::create_dir_all(dir.join(relative).parent().expect("parent")).expect("dir");
            std::fs::write(dir.join(relative), b"added").expect("extra file");
        }
    }
    let (code, out, err) = cli.run(&["diff", "A.app", "B.app"]);
    assert_eq!(
        code,
        1,
        "a differing bundle pair exits 1 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "diff bundles");
    assert_eq!(report["identical"], false);
    let differences = report["differences"].as_array().expect("differences");
    let kinds: Vec<(&str, &str)> = differences
        .iter()
        .map(|entry| {
            (
                entry["kind"].as_str().expect("kind"),
                entry["location"].as_str().expect("location"),
            )
        })
        .collect();
    assert!(
        kinds.contains(&("only_in_b", "Contents/Resources/added.txt")),
        "the added file is reported: {kinds:?}"
    );
    assert!(
        kinds.contains(&("differ", "Contents/Info.plist")),
        "the edited plist is reported: {kinds:?}"
    );
    assert!(
        !kinds
            .iter()
            .any(|(_, location)| *location == "Contents/PkgInfo"),
        "identical files are silent: {kinds:?}"
    );

    // A directory paired with a file is a usage-level diff failure.
    let (code, _, _) = cli.run(&["diff", "A.app", "fixtures/missing"]);
    assert_eq!(code, 1, "a missing path is HBR-0908 (exit 1)");
}

/// The why query forms: a target name chains compile, scan, link and
/// bundle evidence; an unmatched query is HBR-0907 (exit 1).
#[test]
fn why_target_form_chains_and_unmatched_queries_fail_with_hbr_0907() {
    let root = scratch("hm31-why-forms");
    let developer_dir = fake_developer_dir("hm31-why-forms-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };

    // An unmatched query BEFORE any build: no evidence at all.
    let (code, out, err) = cli.run(&["why", "HelloApp"]);
    assert_eq!(
        code,
        1,
        "no evidence yet: HBR-0907 exits 1 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    assert!(
        String::from_utf8_lossy(&err).contains("no build evidence matches the query"),
        "the diagnostic message lands on stderr: {}",
        String::from_utf8_lossy(&err)
    );
    assert!(out.is_empty(), "a failed command prints no JSON object");

    // Build, then the target form: compile, scan, link and bundle nodes.
    let (code, _, _) = cli.run(&["build"]);
    assert_eq!(code, 0, "the build");
    let (code, out, err) = cli.run(&["why", "HelloApp"]);
    assert_eq!(
        code,
        0,
        "why HelloApp exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "why target");
    let actions = report["actions"].as_array().expect("actions");
    let names: Vec<&str> = actions
        .iter()
        .map(|node| node["action"].as_str().expect("action id"))
        .collect();
    for expected in ["swiftc:HelloApp", "link:HelloApp", "bundle:HelloApp"] {
        assert!(
            names.contains(&expected),
            "the chain carries {expected}: {names:?}"
        );
    }
    // The compile node's key and digest come from the real state.
    let compile = actions
        .iter()
        .find(|node| node["action"] == "swiftc:HelloApp")
        .expect("the compile node");
    assert!(
        compile["key"]
            .as_str()
            .expect("key")
            .starts_with("hbr:v1:swiftc:"),
        "the declared key rides the chain: {compile}"
    );
    assert_eq!(compile["output_digest"].as_str().expect("digest").len(), 64);

    // The action form stays exact: the bundle node alone.
    let (code, out, _) = cli.run(&["why", "bundle:HelloApp"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "why action");
    let actions = report["actions"].as_array().expect("actions");
    assert_eq!(
        actions.len(),
        1,
        "an exact action id matches alone: {actions:?}"
    );
    assert_eq!(actions[0]["action"], "bundle:HelloApp");
}

/// explain prints the registry entry for a registered code (HBR-0903's
/// verify mirror) and fails closed on an unregistered one.
#[test]
fn explain_prints_the_registry_entry_and_fails_on_unknown_codes() {
    let root = scratch("hm31-explain");
    let developer_dir = fake_developer_dir("hm31-explain-dev");
    install_demo_app(&root);
    let fake = driver(&ld_path(&developer_dir));
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
    };

    let (code, out, err) = cli.run(&["explain", "HBR-0903"]);
    assert_eq!(
        code,
        0,
        "explain exits 0 (stderr: {})",
        String::from_utf8_lossy(&err)
    );
    let report = one_object(&out, "explain");
    assert_eq!(report["command"], "explain");
    assert_eq!(report["code"], "HBR-0903");
    assert_eq!(report["name"], "verify_mirror");
    assert_eq!(report["crate"], "hbr-cli");

    // Unregistered but well-formed: HBR-0909, exit 1.
    let (code, _, err) = cli.run(&["explain", "HBR-9999"]);
    assert_eq!(code, 1, "an unregistered code exits 1");
    assert!(
        String::from_utf8_lossy(&err).contains("no diagnostic is registered under HBR-9999"),
        "the diagnostic message lands on stderr: {}",
        String::from_utf8_lossy(&err)
    );

    // Malformed: usage error, exit 2.
    let (code, _, _) = cli.run(&["explain", "NOT-A-CODE"]);
    assert_eq!(code, 2, "malformed code text is a usage error");
}
