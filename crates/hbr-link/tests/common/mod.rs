//! Shared T2 fixtures for the `hbr-link` fake-tool tests (§10): a scratch
//! worktree with fake ld/pgr scripts over the `hbr-fixtures`
//! [`FakeDriver`](hbr_fixtures::FakeDriver) — zero real tool invocations,
//! plus a §9 journal reader for the A2 assertions.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_events::{BuildId, Journal};
use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_link::{Ld64Linker, LinkKeyConfig, LinkSession, PeregrineLinker};

/// A fresh scratch worktree rooted at `std::env::temp_dir()`.
pub fn scratch(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-link-{label}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("scratch dir is creatable");
    dir
}

/// The fake ld path, mirroring §5.5's developer-dir layout.
pub fn ld_path(root: &Path) -> PathBuf {
    root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/ld")
}

/// The fake pgr path (§5.5: config → `HBR_PGR` → `PATH`).
pub fn pgr_path(root: &Path) -> PathBuf {
    root.join("tools/pgr")
}

/// The linked-output bytes the fake driver writes: a real Mach-O object.
pub fn linked_bytes(tag: &str) -> Vec<u8> {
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

    /// A [`LinkSession`] over this environment, keyed through `key_config`
    /// (HM-26 A2).
    pub fn session(&self, key_config: LinkKeyConfig) -> LinkSession<'_> {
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
            key_config,
        }
    }

    /// Closes the journal — the MPSC writer drains and the file is
    /// complete — and parses the NDJSON into JSON values (the A2
    /// evidence). Consumes the environment's journal: call it last.
    pub fn close_journal_and_parse(self) -> Vec<serde_json::Value> {
        let journal = self.journal;
        let path = journal.path().to_path_buf();
        journal.close().expect("journal drains and closes");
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
    // The HM-49 capability gate scans the request's real input bytes on
    // every peregrine-driven link: the request inputs are written as
    // real Mach-O objects (no LC_LINKER_OPTION entries).
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir creatable");
    std::fs::write(
        root.join("build/obj/main.o"),
        macho_object(b"common main.o bytes").expect("fixture fits"),
    )
    .expect("input object writable");
    std::fs::write(
        root.join("build/obj/libfootbar.a"),
        macho_object(b"common libfootbar.a bytes").expect("fixture fits"),
    )
    .expect("input object writable");
    let mut steps = Vec::new();
    // Version reads (§5.5 probe): ld -V, pgr --version; the pgr version
    // probe is green or red per the test's needs.
    steps.push(ScriptStep::new(
        &[ld.display().to_string().as_str(), "-V"],
        ToolResponse::plain(0, b"PROJECT:ld64-64.2 (fake)\n".to_vec(), Vec::new()),
    ));
    steps.push(ScriptStep::new(
        &[pgr.display().to_string().as_str(), "--version"],
        ToolResponse::plain(
            i32::from(!pgr_green),
            b"pgr (Peregrine) 0.22.0\n".to_vec(),
            b"probe failed".to_vec(),
        ),
    ));
    for (path, bytes) in outputs(&root) {
        // The HM-26 argv is root-independent: the `-o` value is the
        // repo-relative output path, resolved by the driver's cwd.
        let output_rel = path
            .strip_prefix(&root)
            .expect("outputs live under the scratch root")
            .display()
            .to_string();
        steps.push(
            ScriptStep::new(
                &[ld.display().to_string().as_str(), "-o", output_rel.as_str()],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(path.clone(), bytes.clone()),
        );
        steps.push(
            ScriptStep::new(
                &[
                    pgr.display().to_string().as_str(),
                    "-o",
                    output_rel.as_str(),
                ],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(path, bytes),
        );
    }
    let driver = Arc::new(FakeDriver::new(steps));
    let journal = Journal::open(&root.join("cache"), &BuildId::parse("test").expect("id"))
        .expect("journal opens");
    Common {
        root,
        ld,
        pgr,
        driver,
        journal,
    }
}
