//! HM-116 acceptance pins and scope suite (`milestones/HM-116.md`), the
//! pins quoted verbatim in the comments above their tests (A.12: every
//! pin quoted above its test). The pins run the REAL CLI surface —
//! `run_argv_with_output` parses argv, maps the A.11 exit codes and
//! enforces the one-final-JSON contract — with the §5.4 fake tools, so
//! every command is provable on Linux without Xcode.
//!
//! Plan pins:
//! - A1: "Completions generate for five shells and dynamic completion returns targets and schemes from the project (golden)."
//! - A2: "A mistyped subcommand or flag suggests the closest valid one."
//! - A3: "hobereau explain HBR-xxxx prints the registry long text for every registered code (test iterates the registry)."
//! - A4: "A style test enforces the remediation conventions on every registry entry."

#![deny(missing_docs)]

mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use common::{driver, fake_developer_dir, install_demo_app, ld_path, scratch};
use hbr_cli::completions::CompletionShell;
use hbr_diag::registry;
use hbr_exec::{ToolDriver, ToolResponse};
use hbr_fixtures::{FakeDriver, ScriptStep};

/// The demo app's single target name (the `hello-macos` Package.swift).
const DEMO_TARGET: &str = "HelloApp";

/// The env map the tests inject: the fake developer dir and a scratch
/// cache dir (the status/env surfaces report them; `HOME` is injected
/// separately by the config tests so the user-config writes stay inside
/// the scratch).
fn dev_env(developer_dir: &Path, cache_dir: &Path) -> BTreeMap<String, String> {
    BTreeMap::from([
        (
            "HBR_DEVELOPER_DIR".to_owned(),
            developer_dir.display().to_string(),
        ),
        ("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string()),
    ])
}

/// The A.11 argv runner over a scratch root with the scripted fake tools:
/// every test drives the real surface (`run_argv_with_output`).
struct Cli<'a> {
    root: &'a Path,
    developer_dir: &'a Path,
    driver: Arc<dyn ToolDriver>,
    /// Extra environment entries (the config tests inject `HOME`; the
    /// config-edit test injects the editor).
    env_extra: BTreeMap<String, String>,
}

impl Cli<'_> {
    /// The merged env map one run resolves under.
    fn env_map(&self) -> BTreeMap<String, String> {
        let mut env = dev_env(self.developer_dir, &self.root.join("cache"));
        env.extend(self.env_extra.clone());
        env
    }

    /// Runs one argv (the subcommand plus arguments; `--repo` appended)
    /// and returns `(exit code, stdout, stderr)`. `json` appends the
    /// `--json` flag (the one-final-JSON contract).
    fn run_inner(&self, command: &[&str], json: bool) -> (i32, Vec<u8>, Vec<u8>) {
        let repo = self.root.display().to_string();
        let env = self.env_map();
        let mut argv = vec!["hobereau"];
        argv.extend(command.iter().copied());
        argv.extend(["--repo", repo.as_str()]);
        if json {
            argv.push("--json");
        }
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

    /// The JSON-contract run.
    fn run(&self, command: &[&str]) -> (i32, Vec<u8>, Vec<u8>) {
        self.run_inner(command, true)
    }

    /// The human-channel run (no `--json`).
    fn run_plain(&self, command: &[&str]) -> (i32, Vec<u8>, Vec<u8>) {
        self.run_inner(command, false)
    }

    /// The run with the global flags BEFORE the subcommand — the shape
    /// the trailing-arg surfaces need (`complete-words --` captures
    /// everything after the separator, so `--repo`/`--json` must ride
    /// ahead of it).
    fn run_prepend(&self, command: &[&str], json: bool) -> (i32, Vec<u8>, Vec<u8>) {
        let repo = self.root.display().to_string();
        let env = self.env_map();
        let mut argv = vec!["hobereau", "--repo", repo.as_str()];
        if json {
            argv.push("--json");
        }
        argv.extend(command.iter().copied());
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

/// Builds the test CLI over `root` with the scripted fake tools.
fn cli<'a>(root: &'a Path, developer_dir: &'a Path, driver: &Arc<dyn ToolDriver>) -> Cli<'a> {
    Cli {
        root,
        developer_dir,
        driver: Arc::clone(driver),
        env_extra: BTreeMap::new(),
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

/// A scratch root with the demo app installed and the fake toolchain.
fn demo_root(label: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let root = scratch(label);
    let developer_dir = fake_developer_dir(&format!("{label}-dev"));
    install_demo_app(&root);
    (root, developer_dir)
}

/// HM-116 A1: "Completions generate for five shells and dynamic completion returns targets and schemes from the project (golden)."
#[test]
fn completions_generate_for_five_shells() {
    // The five shells the surface names: bash, zsh, fish, elvish,
    // powershell — exactly clap_complete's Shell set, generated over the
    // real command tree.
    let shells = [
        (CompletionShell::Bash, "_hobereau"),
        (CompletionShell::Zsh, "#compdef hobereau"),
        (CompletionShell::Fish, "complete"),
        (CompletionShell::Elvish, "complete"),
        (CompletionShell::PowerShell, "Register-ArgumentCompleter"),
    ];
    for (shell, hallmark) in shells {
        let script = hbr_cli::completions::script(shell);
        assert!(
            !script.trim().is_empty(),
            "{shell} generates a non-empty script"
        );
        assert!(
            script.contains(hallmark),
            "the {shell} script carries its shell's hallmark {hallmark:?}"
        );
        assert!(
            script.contains("hobereau"),
            "the {shell} script names the binary"
        );
    }
    // The generated scripts follow the A.11 surface: the newest
    // subcommand's name appears in the bash script without any
    // hand-maintained list.
    let bash = hbr_cli::completions::script(CompletionShell::Bash);
    assert!(
        bash.contains("complete-words"),
        "{bash} names the dynamic verb"
    );
    // The bash script is syntactically valid: the syntax check rides the
    // sanctioned process seam (A.1 — every spawn is a ToolDriver run).
    let script_path = std::env::temp_dir().join(format!("hm116-bash-{}.sh", std::process::id()));
    std::fs::write(&script_path, &bash).expect("the script writes");
    let request = hbr_exec::ToolRequest::new(
        &["bash", "-n", script_path.display().to_string().as_str()],
        std::env::temp_dir(),
        "hm116-bash-syntax-check",
    );
    let real: Arc<dyn ToolDriver> = Arc::new(hbr_exec::RealDriver::new());
    let parsed = real
        .run(&request)
        .expect("the bash syntax check spawns through the seam");
    assert_eq!(
        parsed.exit,
        0,
        "bash -n accepts the generated script: {}",
        String::from_utf8_lossy(&parsed.stderr)
    );
    let _ = std::fs::remove_file(&script_path);
}

/// HM-116 A1 (the golden half): the dynamic completion returns the demo
/// project's targets, scheme and destinations; the render is golden.
#[test]
fn dynamic_completion_returns_targets_schemes_and_destinations_golden() {
    let (root, developer_dir) = demo_root("hm116-a1-golden");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    // Targets after `build --target`.
    let (code, out, _) = cli.run_prepend(&["complete-words", "--", "build", "--target", ""], true);
    assert_eq!(code, 0);
    let targets = one_object(&out, "complete-words targets");
    assert_eq!(targets["command"], "complete-words");
    let target_names: Vec<&str> = targets["candidates"]
        .as_array()
        .expect("candidates is an array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        target_names.contains(&DEMO_TARGET),
        "the project's target is a candidate: {target_names:?}"
    );

    // The scheme after `build --scheme`: the manifest project name.
    let (code, out, _) = cli.run_prepend(&["complete-words", "--", "build", "--scheme", ""], true);
    assert_eq!(code, 0);
    let schemes = one_object(&out, "complete-words schemes");
    let scheme_names: Vec<String> = schemes["candidates"]
        .as_array()
        .expect("candidates is an array")
        .iter()
        .filter_map(|value| value.as_str().map(ToOwned::to_owned))
        .collect();
    assert!(
        !scheme_names.is_empty(),
        "the project's scheme is a candidate"
    );

    // Destinations after the xcodebuild shim's `-destination`: the
    // project's platforms spell the xcodebuild destination strings.
    let (code, out, _) = cli.run_prepend(
        &["complete-words", "--", "xcodebuild", "-destination", ""],
        true,
    );
    assert_eq!(code, 0);
    let destinations = one_object(&out, "complete-words destinations");
    let destination_strings: Vec<String> = destinations["candidates"]
        .as_array()
        .expect("candidates is an array")
        .iter()
        .filter_map(|value| value.as_str().map(ToOwned::to_owned))
        .collect();
    assert!(
        destination_strings
            .iter()
            .any(|destination| destination.starts_with("platform=")),
        "the destinations are xcodebuild destination strings: {destination_strings:?}"
    );

    // A partial prefix filters (`--target He` → the HelloApp prefix set).
    let (code, out, _) =
        cli.run_prepend(&["complete-words", "--", "build", "--target", "He"], true);
    assert_eq!(code, 0);
    let filtered = one_object(&out, "complete-words filtered");
    let filtered_names: Vec<&str> = filtered["candidates"]
        .as_array()
        .expect("candidates is an array")
        .iter()
        .filter_map(serde_json::Value::as_str)
        .collect();
    assert!(
        filtered_names.iter().all(|name| name.starts_with("He")),
        "the prefix filters: {filtered_names:?}"
    );

    // The golden: the deterministic render of the three candidate sets
    // over the demo app (sorted, one per line, section headers).
    let mut golden = String::new();
    golden.push_str("# hm116 dynamic completion over examples/hello-macos (schema v1)\n");
    golden.push_str("targets:\n");
    for name in target_names {
        golden.push_str(name);
        golden.push('\n');
    }
    golden.push_str("schemes:\n");
    for name in &scheme_names {
        golden.push_str(name);
        golden.push('\n');
    }
    golden.push_str("destinations:\n");
    for name in &destination_strings {
        golden.push_str(name);
        golden.push('\n');
    }
    let golden_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm116_complete_values_v1.txt");
    hbr_fixtures::golden_check_str(&golden_path, &golden).expect("the golden matches");
}

/// HM-116 A1 (the script golden): the bash script's bytes are pinned so a
/// surface change that silently churns completions is visible.
#[test]
fn bash_script_is_golden() {
    let script = hbr_cli::completions::script(CompletionShell::Bash);
    let golden_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm116_complete_bash_v1.sh");
    hbr_fixtures::golden_check_str(&golden_path, &script).expect("the golden matches");
}

/// HM-116 A2: "A mistyped subcommand or flag suggests the closest valid one."
#[test]
fn mistyped_subcommand_and_flag_suggest_the_closest_valid_one() {
    let (root, developer_dir) = demo_root("hm116-a2");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    // The mistyped subcommand `plam` suggests `plan`; the exit stays the
    // usage code 2.
    let (code, _, err) = cli.run_plain(&["plam"]);
    assert_eq!(code, 2, "a mistyped subcommand is a usage error");
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("did you mean `plan`"),
        "the subcommand suggestion rides stderr: {stderr}"
    );

    // The transposition typo suggests the transposed-back name.
    let (code, _, err) = cli.run_plain(&["biuld"]);
    assert_eq!(code, 2);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("did you mean `build`"),
        "the transposition resolves: {stderr}"
    );

    // The mistyped flag suggests the closest valid flag of the same
    // subcommand.
    let (code, _, err) = cli.run_plain(&["build", "--dryrun"]);
    assert_eq!(code, 2, "a mistyped flag is a usage error");
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("did you mean `--dry-run`"),
        "the flag suggestion rides stderr: {stderr}"
    );

    // A nonsense word suggests nothing (no false hint).
    let (code, _, err) = cli.run_plain(&["zzzzzz"]);
    assert_eq!(code, 2);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        !stderr.contains("did you mean"),
        "no suggestion for a word nothing resembles: {stderr}"
    );
}

/// HM-116 A3: "hobereau explain HBR-xxxx prints the registry long text for every registered code (test iterates the registry)."
#[test]
fn explain_prints_the_long_text_for_every_registered_code() {
    let entries = registry().entries();
    assert!(
        entries.len() > 500,
        "the registry is the append-only whole: {} entries",
        entries.len()
    );
    let env = BTreeMap::new();
    for entry in entries {
        let code = entry.code().to_string();
        let argv = ["hobereau", "explain", code.as_str()];
        let mut out = Vec::new();
        let mut err = Vec::new();
        let exit = hbr_cli::run_argv_with_output(&argv, None, Some(&env), &mut out, &mut err)
            .unwrap_or_else(|error| panic!("{code} explains: {}", error.diagnostic().message()));
        assert_eq!(exit, 0, "{code} explains with exit 0");
        // The human channel carries the one JSON object with the long
        // text: code, name, crate, message, remediation — exactly the
        // registry entry, so the explain output and the rendered
        // diagnostics can never drift.
        let report = one_object(&err, &format!("explain {code}"));
        assert_eq!(report["command"], "explain", "{code} labels itself");
        assert_eq!(report["code"], code);
        assert_eq!(
            report["name"],
            entry.name(),
            "{code} carries the registry name"
        );
        assert_eq!(
            report["crate"],
            entry.crate_name(),
            "{code} carries the owning crate"
        );
        assert_eq!(
            report["message"],
            entry.message(),
            "{code} carries the registry message"
        );
        assert_eq!(
            report["remediation"],
            entry.remediation(),
            "{code} carries the registry remediation"
        );
    }
}

/// The mechanical absolute-path predicate the A4 style test enforces: a
/// whitespace-delimited token that starts with `/`, carries at least two
/// slash segments and contains alphanumeric content is a filesystem
/// path (single-segment URL paths like `/docs` are not).
fn is_absolute_path_token(token: &str) -> bool {
    if !token.starts_with('/') {
        return false;
    }
    let slashes = token.matches('/').count();
    let alnum = token.chars().any(char::is_alphanumeric);
    slashes >= 2 && alnum
}

/// HM-116 A4: "A style test enforces the remediation conventions on every registry entry."
#[test]
fn style_test_enforces_the_remediation_conventions_on_every_registry_entry() {
    let entries = registry().entries();
    assert!(
        entries.len() > 500,
        "the registry is the append-only whole: {} entries",
        entries.len()
    );
    for entry in entries {
        let code = entry.code().to_string();
        let remediation = entry.remediation();
        assert!(
            !remediation.trim().is_empty(),
            "{code}: the remediation is non-empty"
        );
        let first = remediation.trim().chars().next().expect("non-empty above");
        assert!(
            first.is_ascii_lowercase(),
            "{code}: the remediation starts with a lowercase verb (found {first:?}: \
             {remediation:?})"
        );
        let offenders: Vec<&str> = remediation
            .split_whitespace()
            .filter(|token| is_absolute_path_token(token))
            .collect();
        assert!(
            offenders.is_empty(),
            "{code}: the remediation carries no absolute paths (found {offenders:?})"
        );
    }
}

/// The HM-116 help topics: the index lists the registered topics, a
/// topic renders its page, a subcommand name renders the subcommand's
/// help, and an unknown topic refuses typed with the did-you-mean hint.
#[test]
fn help_topics_render_and_unknown_refuses_typed() {
    let (root, developer_dir) = demo_root("hm116-help");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    // `help` with no topic: the root help plus the topic index.
    let (code, out, _) = cli.run_plain(&["help"]);
    assert_eq!(code, 0);
    let stdout = String::from_utf8(out).expect("stdout is utf-8");
    for topic in [
        "topics",
        "exit-codes",
        "config",
        "completions",
        "diagnostics",
        "network",
    ] {
        assert!(stdout.contains(topic), "the index names {topic}: {stdout}");
    }

    // A registered topic renders its page.
    let (code, out, _) = cli.run_plain(&["help", "network"]);
    assert_eq!(code, 0);
    let stdout = String::from_utf8(out).expect("stdout is utf-8");
    assert!(
        stdout.contains("no network I/O by default"),
        "the network page states the policy: {stdout}"
    );

    // A subcommand name renders that subcommand's own help.
    let (code, out, _) = cli.run_plain(&["help", "clean"]);
    assert_eq!(code, 0);
    let stdout = String::from_utf8(out).expect("stdout is utf-8");
    assert!(stdout.contains("Usage:"), "clean's help renders: {stdout}");

    // An unknown topic refuses typed (HBR-0923) with the closest hint.
    let (code, _, err) = cli.run_plain(&["help", "confg"]);
    assert_eq!(code, 1, "an unknown topic is a failure, not a usage error");
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("is not one of the registered topics"),
        "the typed refusal names the topic: {stderr}"
    );
    assert!(
        stderr.contains("did you mean `config`"),
        "the hint rides the message: {stderr}"
    );
}

/// The HM-116 man pages: one page per top-level subcommand plus the root
/// page, every page carrying the roff title and name sections.
#[test]
fn man_pages_cover_the_command_tree() {
    let pages = hbr_cli::completions::man_pages();
    let tree = hbr_cli::cli::command_tree();
    let expected: Vec<String> = std::iter::once("hobereau".to_owned())
        .chain(
            tree.get_subcommands()
                .filter(|sub| sub.get_name() != "help")
                .map(|sub| format!("hobereau-{}", sub.get_name())),
        )
        .collect();
    let names: Vec<&str> = pages.iter().map(|page| page.name.as_str()).collect();
    assert_eq!(
        names.len(),
        expected.len(),
        "one page per subcommand: {names:?}"
    );
    for expected_name in &expected {
        assert!(
            names.contains(&expected_name.as_str()),
            "the page {expected_name} exists: {names:?}"
        );
    }
    for page in &pages {
        assert!(
            page.roff.contains(".TH") && page.roff.contains(".SH"),
            "{} carries the roff title and section headers",
            page.name
        );
        assert!(!page.roff.trim().is_empty(), "{} is non-empty", page.name);
    }
    let root_page = pages
        .iter()
        .find(|page| page.name == "hobereau")
        .expect("the root page exists");
    assert!(
        root_page.roff.contains("build orchestrator"),
        "the root page carries the about text: {}",
        root_page.roff
    );
}

/// The HM-116 config surface: get/list read the layered configuration,
/// set validates against the schema and writes the user layer only,
/// unknown keys and invalid values refuse typed, and the written layer
/// wins the next resolution.
#[test]
fn config_get_set_list_edit_the_user_layer() {
    let (root, developer_dir) = demo_root("hm116-config");
    let fake = driver(&ld_path(&developer_dir));
    let home = scratch("hm116-config-home");
    let mut extra = BTreeMap::new();
    extra.insert("HOME".to_owned(), home.display().to_string());
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
        env_extra: extra,
    };

    // `config list`: every writable key with its value and origin.
    let (code, out, _) = cli.run(&["config", "list"]);
    assert_eq!(code, 0);
    let list = one_object(&out, "config list");
    let keys: Vec<&str> = list["keys"]
        .as_array()
        .expect("keys is an array")
        .iter()
        .filter_map(|entry| entry["key"].as_str())
        .collect();
    assert_eq!(keys.len(), 5, "the five writable keys: {keys:?}");
    assert!(keys.contains(&"build.jobs"));

    // `config get`: the effective value and the winning layer. The demo
    // manifest sets build.jobs (the repo layer wins), so the get asserts
    // the resolution keeps its origin rendering; the set below uses
    // cache.verify, which the demo manifest does NOT set — the user
    // layer wins it.
    let (code, out, _) = cli.run(&["config", "get", "build.jobs"]);
    assert_eq!(code, 0);
    let get = one_object(&out, "config get");
    assert_eq!(get["value"], 2, "the repo layer's jobs are effective");
    assert!(
        get["origin"].as_str().expect("origin").contains("repo"),
        "the repo layer wins build.jobs: {}",
        get["origin"]
    );
    let (code, out, _) = cli.run(&["config", "get", "cache.verify"]);
    assert_eq!(code, 0);
    let get = one_object(&out, "config get cache.verify");
    assert_eq!(get["value"], false, "the default layer wins initially");
    assert!(
        get["origin"].as_str().expect("origin").contains("defaults"),
        "the origin names the defaults layer: {}",
        get["origin"]
    );

    // `config set`: validates, then writes the user layer atomically.
    let (code, out, _) = cli.run(&["config", "set", "cache.verify", "true"]);
    assert_eq!(code, 0, "{out:?}");
    let set = one_object(&out, "config set");
    assert_eq!(set["value"], true);
    let written_to = set["written_to"].as_str().expect("the write path");
    assert!(Path::new(written_to).is_file(), "the user config exists");

    // The written layer wins the next resolution.
    let (code, out, _) = cli.run(&["config", "get", "cache.verify"]);
    assert_eq!(code, 0);
    let get = one_object(&out, "config get after set");
    assert_eq!(get["value"], true, "the user layer's value is effective");
    assert!(
        get["origin"].as_str().expect("origin").contains("user"),
        "the user layer wins: {}",
        get["origin"]
    );

    // An unknown key refuses typed (HBR-0924).
    let (code, _, err) = cli.run(&["config", "set", "bogus.key", "1"]);
    assert_eq!(code, 1);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("is not a writable config key"),
        "the typed refusal names the key: {stderr}"
    );

    // An invalid value refuses typed (HBR-0925) — the write never lands.
    let (code, _, err) = cli.run(&["config", "set", "build.jobs", "notanumber"]);
    assert_eq!(code, 1);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("is invalid"),
        "the typed refusal names the value: {stderr}"
    );
    let (code, out, _) = cli.run(&["config", "get", "cache.verify"]);
    assert_eq!(code, 0);
    let get = one_object(&out, "config get after refusal");
    assert_eq!(get["value"], true, "the refused write did not land");

    // `config edit` spawns $EDITOR through the sanctioned seam.
    let editor_log = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["myeditor"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]));
    let mut extra = BTreeMap::new();
    extra.insert("EDITOR".to_owned(), "myeditor".to_owned());
    extra.insert("HOME".to_owned(), home.display().to_string());
    let editor_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&editor_log) as Arc<dyn ToolDriver>,
        env_extra: extra,
    };
    let (code, out, _) = editor_cli.run(&["config", "edit"]);
    assert_eq!(code, 0, "{out:?}");
    let edit = one_object(&out, "config edit");
    assert_eq!(edit["editor"], "myeditor");
    let invocations = editor_log.invocations();
    assert_eq!(
        invocations.len(),
        1,
        "exactly one editor spawn through the seam"
    );
    assert_eq!(invocations[0].argv[0], "myeditor");

    // No editor refuses typed (HBR-0927).
    let no_editor = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::from([("HOME".to_owned(), home.display().to_string())]),
    };
    let (code, _, err) = no_editor.run(&["config", "edit"]);
    assert_eq!(code, 1);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("no editor is available"),
        "the typed refusal names the missing editor: {stderr}"
    );
}

/// The HM-116 env report: the schema-versioned document with the paths,
/// the effective config and the network policy — and zero subprocess
/// spawns (the env surface never runs a tool, never networks).
#[test]
fn env_reports_the_environment_with_zero_spawns() {
    let (root, developer_dir) = demo_root("hm116-env");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    let spawns_before = fake.invocations().len();
    let (code, out, _) = cli.run(&["env"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "env");
    assert_eq!(report["schema"], "hobereau-env-v1");
    assert_eq!(
        report["paths"]["cache_dir"],
        root.join("cache").display().to_string()
    );
    assert_eq!(
        report["config"]["backend"], "auto",
        "the effective config rides the report"
    );
    assert_eq!(
        report["network"],
        "none by default; `hobereau upgrade` is the only networked command"
    );
    assert_eq!(
        fake.invocations().len(),
        spawns_before,
        "the env report spawns nothing"
    );
}

/// The HM-116 no-args status screen: `hobereau` with no subcommand
/// answers exit 0 with the plain screen (and `--json` rides the
/// schema-versioned object), and states the network policy.
#[test]
fn no_args_answers_the_status_screen() {
    let (root, developer_dir) = demo_root("hm116-status");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    let (code, _, err) = cli.run_plain(&[]);
    assert_eq!(
        code, 0,
        "the no-args screen is a success, not a usage error"
    );
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("hobereau 0."),
        "the version renders: {stderr}"
    );
    assert!(
        stderr.contains("network: none by default"),
        "the policy line renders: {stderr}"
    );
    assert!(
        stderr.contains("project: HelloApp"),
        "the detected project renders: {stderr}"
    );

    // `--json` on the same line rides the one-final-JSON contract.
    let (code, out, _) = cli.run(&[]);
    assert_eq!(code, 0);
    let report = one_object(&out, "status --json");
    assert_eq!(report["schema"], "hobereau-status-v1");
    assert_eq!(report["project"]["name"], "HelloApp");
    assert_eq!(report["daemon"]["socket_present"], false);
}

/// The HM-116 doctor --fix: the safe-fix pass repairs the missing cache
/// directory, cleans the stale daemon socket, reports every check it
/// refuses to touch as `no_safe_fix`, and the dry-run reports the
/// would-fix without touching anything.
#[test]
fn doctor_fix_applies_the_safe_fixes_only() {
    let (root, developer_dir) = demo_root("hm116-doctor-fix");
    let fake = driver(&ld_path(&developer_dir));
    // The cache dir the doctor configures does NOT exist yet.
    let cache_dir = root.join("fix-cache");
    let mut extra = BTreeMap::new();
    extra.insert("HBR_CACHE_DIR".to_owned(), cache_dir.display().to_string());
    let stale_socket_dir = root.join(".hobereau/daemon");
    std::fs::create_dir_all(&stale_socket_dir).expect("the daemon runtime dir");
    std::fs::write(stale_socket_dir.join("daemon.sock"), b"stale").expect("the stale socket");
    std::fs::write(stale_socket_dir.join("lock"), b"stale").expect("the stale lock");
    let cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: Arc::clone(&fake) as Arc<dyn ToolDriver>,
        env_extra: extra.clone(),
    };

    // The dry-run: the would-fix reports, nothing lands.
    let (code, out, _) = cli.run(&["doctor", "--fix", "--dry-run"]);
    assert_eq!(code, 0, "{out:?}");
    let report = one_object(&out, "doctor --fix --dry-run");
    let fixes = report["fixes"].as_array().expect("the fixes array");
    assert!(
        fixes
            .iter()
            .any(|fix| fix["check"] == "cache_dir" && fix["outcome"] == "would_fix"),
        "the cache fix reports the would-fix: {fixes:?}"
    );
    assert!(
        !cache_dir.exists(),
        "the dry-run creates nothing: {cache_dir:?}"
    );
    assert!(
        stale_socket_dir.join("daemon.sock").is_file(),
        "the dry-run removes nothing"
    );
    assert!(
        fixes
            .iter()
            .any(|fix| fix["check"] == "xcode" && fix["outcome"] == "no_safe_fix"),
        "the toolchain checks refuse a fix: {fixes:?}"
    );

    // The real pass: the cache dir is created, the stale socket goes.
    let (code, out, _) = cli.run(&["doctor", "--fix"]);
    assert_eq!(code, 0, "{out:?}");
    let report = one_object(&out, "doctor --fix");
    let fixes = report["fixes"].as_array().expect("the fixes array");
    assert!(
        fixes
            .iter()
            .any(|fix| fix["check"] == "cache_dir" && fix["outcome"] == "fix_applied"),
        "the cache fix lands: {fixes:?}"
    );
    assert!(cache_dir.is_dir(), "the fix creates the cache directory");
    assert!(
        !stale_socket_dir.join("daemon.sock").exists() && !stale_socket_dir.join("lock").exists(),
        "the stale runtime files go: {:?}",
        std::fs::read_dir(&stale_socket_dir)
            .map(|entries| entries.filter_map(std::result::Result::ok).count())
    );
}

/// The HM-116 upgrade surface: the check answers through the sanctioned
/// seam (the one networked command), compares the release tag against
/// the running version, and `--apply` refuses typed when the archive
/// carries no `hobereau` member (the happy-path replace is the release
/// lane's — the test process must not replace its own executable).
#[test]
fn upgrade_checks_the_latest_release_through_the_seam() {
    let (root, developer_dir) = demo_root("hm116-upgrade");

    // The check: a newer release answers with the download URL and the
    // apply note; nothing downloads without --apply.
    let curl_json = br#"{"tag_name":"v9.9.9","name":"v9.9.9"}"#;
    let scripted = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["curl", "-fsSL"],
        ToolResponse::plain(0, curl_json.to_vec(), Vec::new()),
    )]));
    let upgrade_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: scripted.clone() as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::new(),
    };
    let (code, out, _) = upgrade_cli.run(&["upgrade"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "upgrade check");
    assert_eq!(report["command"], "upgrade");
    assert_eq!(report["running"], "0.1.0");
    assert_eq!(report["latest"], "v9.9.9");
    assert_eq!(report["up_to_date"], false);
    assert_eq!(report["applied"], false);
    // The URL names the RUNNING host's archive (the release workflow
    // stages one per `<arch>-<os>` triple), so the expectation mirrors
    // `upgrade::host_target`'s mapping instead of pinning the x86_64
    // runner's triple — a hard-coded x86_64 URL fails on Apple Silicon.
    let triple = match (std::env::consts::ARCH, std::env::consts::OS) {
        ("x86_64", "linux") => "x86_64-unknown-linux-gnu",
        ("aarch64", "linux") => "aarch64-unknown-linux-gnu",
        ("x86_64", "macos") => "x86_64-apple-darwin",
        ("aarch64", "macos") => "aarch64-apple-darwin",
        ("x86_64", "windows") => "x86_64-pc-windows-msvc",
        ("aarch64", "windows") => "aarch64-pc-windows-msvc",
        _ => "unknown-target",
    };
    assert_eq!(
        report["download"],
        format!(
            "https://github.com/elcoosp/hobereau/releases/download/v9.9.9/hobereau-{triple}.tar.gz"
        )
    );
    let invocations = scripted.invocations();
    assert_eq!(invocations.len(), 1, "the check makes exactly one request");
    assert_eq!(invocations[0].argv[0], "curl", "the request rides the seam");

    // Up to date: the running version matches the release.
    let same = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["curl", "-fsSL"],
        ToolResponse::plain(0, br#"{"tag_name":"v0.1.0"}"#.to_vec(), Vec::new()),
    )]));
    let same_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: same as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::new(),
    };
    let (code, out, _) = same_cli.run(&["upgrade"]);
    assert_eq!(code, 0);
    let report = one_object(&out, "upgrade up-to-date");
    assert_eq!(report["up_to_date"], true);

    // A failed request refuses typed (HBR-0928).
    let failed = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["curl", "-fsSL"],
        ToolResponse::plain(7, Vec::new(), Vec::new()),
    )]));
    let failed_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: failed as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::new(),
    };
    let (code, _, err) = failed_cli.run(&["upgrade"]);
    assert_eq!(code, 1);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("the upgrade check failed"),
        "the typed refusal names the failed check: {stderr}"
    );

    // The apply refusal: the archive downloads but the extraction yields
    // no `hobereau` member (HBR-0929) — the replacement never touches
    // the running binary without a real member.
    let apply = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl", "-fsSL"],
            ToolResponse::plain(0, curl_json.to_vec(), Vec::new()),
        )
        .creates(
            ".hobereau/tmp/upgrade/hobereau-archive.tar.gz",
            b"tar gz bytes".to_vec(),
        ),
        // The HM-123 member audit runs before any extraction (the listing
        // is the honest release layout: the `hobereau` member name).
        ScriptStep::new(
            &["tar", "-tvzf"],
            ToolResponse::plain(0, b"hobereau\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["tar", "-xzf"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]));
    let apply_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: apply as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::new(),
    };
    let (code, _, err) = apply_cli.run(&["upgrade", "--apply"]);
    assert_eq!(code, 1);
    let stderr = String::from_utf8(err).expect("stderr is utf-8");
    assert!(
        stderr.contains("the upgrade apply refused"),
        "the apply refusal is typed: {stderr}"
    );
    assert!(
        stderr.contains("no hobereau member"),
        "the refusal names the missing member: {stderr}"
    );
}

/// The no-network-by-default proof: every read-only surface records
/// zero tool invocations (nothing network-capable runs implicitly); the
/// upgrade check is the only surface whose recorded seam carries a URL
/// request.
#[test]
fn no_network_by_default_and_upgrade_is_the_only_networked_surface() {
    let (root, developer_dir) = demo_root("hm116-network");
    let fake = driver(&ld_path(&developer_dir));
    let cli = cli(
        &root,
        &developer_dir,
        &(Arc::clone(&fake) as Arc<dyn ToolDriver>),
    );

    let baseline = fake.invocations().len();
    for command in [
        vec!["env"],
        vec!["config", "list"],
        vec!["explain", "HBR-0902"],
        vec!["help", "network"],
    ] {
        let (code, _, _) = cli.run(&command);
        assert_eq!(code, 0, "{command:?} answers");
        let recorded = fake.invocations()[baseline..].to_vec();
        assert!(
            recorded.iter().all(|request| request.argv[0] != "curl"),
            "{command:?} records no network request: {recorded:?}"
        );
    }
    let (code, _, _) = cli.run(&[]);
    assert_eq!(code, 0, "the status screen answers");
    let recorded = fake.invocations()[baseline..].to_vec();
    assert!(
        recorded.iter().all(|request| request.argv[0] != "curl"),
        "the status screen records no network request"
    );

    // The upgrade check is the explicit exception.
    let curl = Arc::new(FakeDriver::new(vec![ScriptStep::new(
        &["curl", "-fsSL"],
        ToolResponse::plain(0, br#"{"tag_name":"v0.1.0"}"#.to_vec(), Vec::new()),
    )]));
    let upgrade_cli = Cli {
        root: &root,
        developer_dir: &developer_dir,
        driver: curl.clone() as Arc<dyn ToolDriver>,
        env_extra: BTreeMap::new(),
    };
    let (code, _, _) = upgrade_cli.run(&["upgrade"]);
    assert_eq!(code, 0);
    let requests = curl.invocations();
    assert_eq!(requests.len(), 1, "exactly the upgrade's request");
    assert!(
        requests[0]
            .argv
            .iter()
            .any(|word| word.contains("https://")),
        "the upgrade's request names the release endpoint"
    );
}
