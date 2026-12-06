//! Shared T2 fixtures for the `hbr-link` fake-tool tests (§10): a scratch
//! worktree with fake ld/pgr scripts over the `hbr-fixtures`
//! [`FakeDriver`](hbr_fixtures::FakeDriver) — zero real tool invocations,
//! plus a §9 journal reader for the A2 assertions.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_fixtures::{FakeDriver, ScriptStep, ToolResponse, macho_object};
use hbr_graph::Journal;
use hbr_link::{Ld64Linker, LinkSession, PeregrineLinker};
use hbr_toolchain::ToolDriver;

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The fake ld path, mirroring §5.5's developer-dir layout.
fn ld_path(root: &Path) -> PathBuf {
    root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

/// The fake pgr path (§5.5: config → `HBR_PGR` → `PATH`).
fn pgr_path(root: &Path) -> PathBuf {
    root.join("tools/pgr")
}

/// The linked-output bytes the fake driver writes: a real Mach-O object.
fn linked_bytes(tag: &str) -> Vec<u8> {
    macho_object(format!("{tag} text section").as_bytes()).expect("fixture fits")
}

/// The scripted test environment: root, driver, journal, tool paths.
pub struct Common {
    /// The fake worktree root.
    pub root: PathBuf,
    /// The fake ld path.
    pub ld: PathBuf,
    /// The fake pgr path.
    pub pgr: PathBuf,
    /// The scripted §5.4 driver.
    pub driver: Arc<FakeDriver>,
    /// The §9 journal under `<root>/cache/journals`.
    pub journal: Journal,
}

impl Common {
    /// The ld path.
    pub fn ld_path(&self) -> PathBuf {
        self.ld.clone()
    }

    /// The pgr path.
    pub fn pgr_path(&self) -> PathBuf {
        self.pgr.clone()
    }

    /// A [`LinkSession`] over this environment.
    pub fn session(&self, build_id: &str) -> LinkSession<'_> {
        LinkSession {
            ld64: Ld64Linker::new(
                self.ld_path(),
                self.root.clone(),
                Arc::clone(&self.driver) as Arc<dyn ToolDriver>,
            ),
            peregrine: Some(PeregrineLinker::new(
                self.pgr_path(),
                self.root.clone(),
                Arc::clone(&self.driver) as Arc<dyn ToolDriver>,
            )),
            journal: &self.journal,
            build_id: build_id.to_owned(),
        }
    }

    /// Parses the journal NDJSON into JSON values (the A2 evidence).
    pub fn journal_events(&self) -> Vec<serde_json::Value> {
        let path = self.journal.path().to_path_buf();
        let text = std::fs::read_to_string(path).unwrap_or_default();
        text.lines()
            .filter(|line| !line.is_empty())
            .map(|line| serde_json::from_str(line).expect("journal lines are JSON"))
            .collect()
    }
}

/// The standard environment: green or red peregrine version probe, one
/// linked output per declared path. The two verify passes produce the
/// same bytes (the A3 equality case).
pub fn setup(label: &str, pgr_green: bool) -> Common {
    setup_with_outputs(label, pgr_green, |root| {
        vec![
            (root.join("build/bin/app"), linked_bytes("plain link")),
            (root.join("build/verify/a/app"), linked_bytes("verify pass")),
            (root.join("build/verify/b/app"), linked_bytes("verify pass")),
            (
                root.join("build/probe/peregrine/linked.out"),
                linked_bytes("peregrine probe link"),
            ),
            (
                root.join("build/probe/ld64/linked.out"),
                linked_bytes("ld64 probe link"),
            ),
        ]
    })
}

/// The A3 differing variant: the two verify outputs carry different bytes.
pub fn setup_differing(label: &str, pgr_green: bool) -> Common {
    setup_with_outputs(label, pgr_green, |root| {
        vec![
            (root.join("build/bin/app"), linked_bytes("plain link")),
            (
                root.join("build/verify/a/app"),
                linked_bytes("verify pass a"),
            ),
            (
                root.join("build/verify/b/app"),
                linked_bytes("verify pass b — DIFFERENT"),
            ),
            (
                root.join("build/probe/peregrine/linked.out"),
                linked_bytes("peregrine probe link"),
            ),
            (
                root.join("build/probe/ld64/linked.out"),
                linked_bytes("ld64 probe link"),
            ),
        ]
    })
}

/// The probe variant: the fixture-link output is not a Mach-O, so the
/// `object`-crate parse must reject it.
pub fn setup_garbage_output(label: &str, pgr_green: bool) -> Common {
    setup_with_outputs(label, pgr_green, |root| {
        let garbage = b"this is not a Mach-O file, only plain text bytes".to_vec();
        vec![
            (root.join("build/bin/app"), linked_bytes("plain link")),
            (
                root.join("build/probe/peregrine/linked.out"),
                garbage.clone(),
            ),
            (root.join("build/probe/ld64/linked.out"), garbage),
        ]
    })
}

fn setup_with_outputs<F>(label: &str, pgr_green: bool, outputs: F) -> Common
where
    F: Fn(&Path) -> Vec<(PathBuf, Vec<u8>)>,
{
    let root = scratch(label);
    let ld = ld_path(&root);
    let pgr = pgr_path(&root);
    let mut steps = Vec::new();
    // Version reads (§5.5 probe): ld -V, pgr --version; the pgr version
    // probe is green or red per the test's needs.
    steps.push(ScriptStep::new(
        &[ld.display().to_string().as_str(), "-V"],
        ToolResponse {
            exit: 0,
            stdout: b"PROJECT:ld64-64.2 (fake)\n".to_vec(),
            stderr: Vec::new(),

            ..Default::default()
        },
    ));
    steps.push(ScriptStep::new(
        &[pgr.display().to_string().as_str(), "--version"],
        ToolResponse {
            exit: i32::from(!pgr_green),
            stdout: b"pgr 1.2.3 (peregrine)\n".to_vec(),
            stderr: b"probe failed".to_vec(),

            ..Default::default()
        },
    ));
    for (path, bytes) in outputs(&root) {
        let display = path.display().to_string();
        steps.push(
            ScriptStep::new(
                &[ld.display().to_string().as_str(), "-o", display.as_str()],
                ToolResponse {
                    exit: 0,
                    stdout: Vec::new(),
                    stderr: Vec::new(),

                    ..Default::default()
                },
            )
            .creates(path.clone(), bytes.clone()),
        );
        steps.push(
            ScriptStep::new(
                &[pgr.display().to_string().as_str(), "-o", display.as_str()],
                ToolResponse {
                    exit: 0,
                    stdout: Vec::new(),
                    stderr: Vec::new(),

                    ..Default::default()
                },
            )
            .creates(path, bytes),
        );
    }
    let driver = Arc::new(FakeDriver::new(steps));
    let journal = Journal::open(&root.join("cache"), "test").expect("journal opens");
    Common {
        root,
        ld,
        pgr,
        driver,
        journal,
    }
}
