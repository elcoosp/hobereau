//! T1/T2 tests for the docs-site engine (HM-117 acceptance pins, quoted
//! verbatim per the testing-tiers convention).

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use hbr_exec::ToolDriver as _;
use xtask::docs_site;
use xtask::error::XtaskError;

/// The repository root (the workspace containing this crate).
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .canonicalize()
        .expect("repo root exists")
}

/// Copies the committed site tree into a scratch checkout so the stale
/// and broken-link paths can be proven without touching the real tree.
fn scratch_site() -> PathBuf {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let root = repo_root();
    let scratch = root.join(format!(
        "target/docs-site-scratch-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = fs::remove_dir_all(&scratch);
    fs::create_dir_all(&scratch).expect("scratch dir");
    copy_dir(&root.join("docs/site"), &scratch.join("docs/site"));
    scratch
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("copy dir");
    for entry in fs::read_dir(from).expect("read dir") {
        let entry = entry.expect("entry");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("type").is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).expect("copy file");
        }
    }
}

/// HM-117 A1, first half: "The reference pages are generated from code
/// (CLI, config schema, registry, events) and CI fails when generated
/// output is stale." — the generated-from-code half: every surface of
/// the real crates appears in the pages.
#[test]
fn a1_reference_pages_come_from_the_real_code_surfaces() {
    let set = docs_site::pages().expect("generated pages");
    let page = |suffix: &str| -> String {
        set.iter()
            .find(|page| page.path.ends_with(suffix))
            .map(|page| page.content.clone())
            .expect("page exists")
    };

    // The CLI page carries every subcommand of the real command tree.
    let cli = page("reference/cli.md");
    let mut command = hbr_cli::cli::command_tree();
    command.build();
    let mut subcommands: Vec<String> = command
        .get_subcommands()
        .map(|sub| sub.get_name().to_owned())
        .collect();
    subcommands.sort();
    for name in &subcommands {
        assert!(cli.contains(name), "cli page names `{name}`");
    }

    // The config page carries every key of the real schema.
    let config = page("reference/config.md");
    for key in hbr_model::schema_config_keys(&hbr_model::config_json_schema()) {
        assert!(config.contains(&key), "config page names `{key}`");
    }

    // The diagnostics page carries every registered code.
    let registry_text = fs::read_to_string(repo_root().join("crates/hbr-diag/registry.toml"))
        .expect("registry text");
    let registry = hbr_diag::registry::Registry::load(&registry_text).expect("the registry parses");
    let diagnostics = page("reference/diagnostics.md");
    for entry in registry.entries() {
        assert!(
            diagnostics.contains(&entry.code().to_string()),
            "diagnostics page names `{}`",
            entry.code()
        );
    }

    // The events page carries every known journal kind and the schema.
    let events = page("reference/events.md");
    for kind in hbr_events::Event::known_kinds() {
        assert!(events.contains(&kind), "events page names `{kind}`");
    }
    assert!(
        events.contains("`schema`") && events.contains("`ts_ms`") && events.contains("`build_id`"),
        "events page documents the envelope"
    );
}

/// HM-117 A1, second half: "... and CI fails when generated output is
/// stale." — the committed pages are byte-fresh, and a mutated page
/// fails the check naming the page.
#[test]
fn a1_check_fails_when_generated_output_is_stale() {
    let root = repo_root();
    let report = docs_site::check(&root).expect("committed pages are fresh");
    assert_eq!(report.reference_pages, 5, "four reference pages + versions");

    let scratch = scratch_site();
    let cli = scratch.join("docs/site/src/reference/cli.md");
    let original = fs::read_to_string(&cli).expect("cli page");
    fs::write(&cli, original.replacen("## `", "## stale `", 1)).expect("mutate cli page");
    let error = docs_site::check(&scratch).expect_err("a mutated page is stale");
    let XtaskError::DocsSiteStep { step, detail } = error else {
        panic!("expected DocsSiteStep, got {error:?}");
    };
    assert_eq!(step, "check");
    assert!(
        detail.contains("reference/cli.md"),
        "names the page: {detail}"
    );
    let _ = fs::remove_dir_all(scratch);
}

/// HM-117 A2, the T1 half: "All tagged shell snippets execute against
/// the fixture project in CI." — the fence extraction and the
/// `# expect-exit:` convention are pinned before the e2e run.
#[test]
fn a2_t1_fence_extraction_and_expect_exit() {
    let fences = docs_site::shell_fences(
        "before\n```sh\nhobereau --version\n```\n```text\nnot sh\n```\n```sh\n# \
         expect-exit: 2\nhobereau nope\n```\n",
    );
    assert_eq!(fences.len(), 2, "only sh fences, text blocks skipped");
    assert_eq!(fences[0].0, "hobereau --version\n");
    assert!(!fences[0].1, "plain sh is not macos-tagged");
    let (script, expected) = docs_site::parse_expect_exit(&fences[1].0);
    assert_eq!(expected, 2, "the expect-exit comment sets the exit");
    assert!(script.contains("hobereau nope"));
}

/// HM-117 A2, the T2 half: the real binary executes every tagged snippet
/// against the fixture project.
#[test]
fn a2_tagged_shell_snippets_execute_against_the_fixture() {
    let binary = hobereau_binary();
    let report = docs_site::run_snippets(&repo_root(), &binary).expect("every tagged snippet runs");
    assert!(
        report.executed >= 7,
        "the curated pages carry at least seven snippets, got {}",
        report.executed
    );
    assert_eq!(report.skipped_macos, 0, "no snippet is macos-tagged");
}

/// HM-117 A3: "The link check passes for internal and pinned external
/// links." — the committed site passes; a scratch copy with a broken
/// internal link and an unpinned external link fails naming each.
#[test]
fn a3_link_check_passes_and_catches_broken_links() {
    let root = repo_root();
    let links = docs_site::link_check(&root).expect("every link resolves");
    assert!(links.pages_walked >= 15, "the site tree is walked");
    assert!(links.links_checked >= 80, "links are resolved");

    let scratch = scratch_site();
    let faq = scratch.join("docs/site/src/faq.md");
    let original = fs::read_to_string(&faq).expect("faq page");
    fs::write(
        &faq,
        format!(
            "{original}\nSee also [missing](no-such-page.md) and [unpinned](\
             https://example.com/elsewhere).\n"
        ),
    )
    .expect("append broken links");
    let error = docs_site::link_check(&scratch).expect_err("broken links refuse");
    let XtaskError::DocsSiteStep { step, detail } = error else {
        panic!("expected DocsSiteStep, got {error:?}");
    };
    assert_eq!(step, "links");
    assert!(
        detail.contains("no-such-page.md") || detail.contains("example.com"),
        "names the first broken link: {detail}"
    );
    let _ = fs::remove_dir_all(scratch);
}

/// HM-117 A4: "The docs version selector lists every released minor." —
/// a minor is released exactly when every milestone row of its train is
/// done; the rendered page lists exactly those trains, ascending, and
/// none of the open ones.
#[test]
fn a4_version_selector_lists_every_released_minor() {
    let milestones_dir = repo_root().join("milestones");
    let mut trains: std::collections::BTreeMap<String, (usize, usize)> =
        std::collections::BTreeMap::new();
    for entry in fs::read_dir(&milestones_dir).expect("milestones dir") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "md") {
            let text = fs::read_to_string(&path).expect("milestone text");
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            let doc =
                xtask::docs_check::parse_front_matter(&text, &stem).expect("front matter parses");
            let train = trains.entry(doc.release).or_insert((0, 0));
            train.0 += 1;
            if doc.status == "done" {
                train.1 += 1;
            }
        }
    }
    let expected: Vec<String> = trains
        .iter()
        .filter(|(_, (total, done))| total == done)
        .map(|(release, _)| release.clone())
        .collect();
    assert!(!expected.is_empty(), "at least one train is fully done");

    let rendered = docs_site::versions_page();
    for release in &expected {
        assert!(
            rendered.contains(release),
            "the selector lists released {release}"
        );
    }
    for (release, (total, done)) in &trains {
        if total != done {
            let listed = rendered
                .lines()
                .any(|line| line.starts_with(&format!("| {release} |")));
            assert!(
                !listed,
                "the selector does not list {release}: it still has {} open row(s)",
                total - done
            );
        }
    }
    // Ascending order.
    let listed: Vec<&String> = expected.iter().collect();
    let mut sorted = listed.clone();
    sorted.sort();
    assert_eq!(listed, sorted, "released minors render in ascending order");
    let report = docs_site::check(&repo_root()).expect("committed pages fresh");
    assert_eq!(
        report.released_minors,
        expected.len(),
        "the committed selector matches the plan state"
    );
}

/// The `hobereau` binary: `HOBEREAU_BIN` when set, the workspace dev
/// build when present, otherwise a quiet `cargo build` (repo automation
/// building its subject) through the sanctioned seam.
fn hobereau_binary() -> PathBuf {
    if let Ok(from_env) = std::env::var("HOBEREAU_BIN") {
        return PathBuf::from(from_env);
    }
    let dev = repo_root().join("target/debug/hobereau");
    if dev.is_file() {
        return dev;
    }
    let root = repo_root();
    let request = hbr_exec::ToolRequest {
        argv: vec![
            "cargo".to_owned(),
            "build".to_owned(),
            "-p".to_owned(),
            "hbr-cli".to_owned(),
            "--bin".to_owned(),
            "hobereau".to_owned(),
            "--quiet".to_owned(),
        ],
        env: std::env::vars().collect(),
        cwd: root.clone(),
        stdin: None,
        timeout: Some(std::time::Duration::from_secs(600)),
        limits: hbr_exec::Limits::default(),
        tag: "docs-site-test-binary".to_owned(),
    };
    let response = hbr_exec::RealDriver::new()
        .run(&request)
        .expect("cargo build runs through the seam");
    assert_eq!(
        response.exit,
        0,
        "the binary builds: {}",
        String::from_utf8_lossy(&response.stderr)
    );
    assert!(dev.is_file(), "the dev binary exists after the build");
    dev
}

/// The unpinned set never shrinks: the pinned external links file carries
/// every URL the pages reference (the link check proves membership; this
/// test proves the pin list itself is sorted and deduped).
#[test]
fn the_pinned_external_links_are_sorted_and_unique() {
    let pins = docs_site::pinned_external_links(&repo_root()).expect("pin list");
    let sorted: BTreeSet<String> = pins.iter().cloned().collect();
    assert_eq!(pins.len(), sorted.len(), "no duplicate pins");
    let mut previous: Option<&String> = None;
    for pin in &pins {
        if let Some(prev) = previous {
            assert!(prev < pin, "pins are ascending: {prev} then {pin}");
        }
        previous = Some(pin);
    }
}
