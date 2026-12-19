//! HM-27 test fixtures (used only by the `hm27_pins` test binary): the
//! pgr machine-output artifacts conformed to the RECORDED REAL shapes
//! (the recorded-truth stamp: peregrine
//! `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, `pgr (Peregrine) 0.22.0`,
//! binary sha256
//! `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`):
//! the bare `--time-json` flag prints the report line on STDOUT, the
//! `-dependency_info` record is `0x00 + version + NUL` followed by
//! `(opcode, path, NUL)` rows, and the payload renderer for the A4/A5
//! event goldens and the setup variants — the artifact, version, pin and
//! strict environments. Built on the shared [`crate::common`] core
//! (scratch root, fake tool paths, the scripted [`FakeDriver`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use hbr_events::{BuildId, Journal};
use hbr_exec::ToolDriver;
use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_link::{Ld64Linker, LinkKeyConfig, LinkSession, PeregrineLinker, PgrLinkOptions};

use crate::common::{Common, ld_path, linked_bytes, pgr_path, scratch};

/// The recorded REAL `--time-json` interchange line (the A4 recorded
/// real output: the stdout JSON line — `phases[]` rows with a phase
/// token, a `detail` object whose `kind` names the detail, the wall time
/// in whole microseconds as `elapsed_us`, then `emit_us`/`total_us` and
/// `notes[]`).
#[must_use]
pub fn recorded_time_json() -> Vec<u8> {
    std::fs::read(
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_time_json_v1.json"),
    )
    .expect("the recorded time-json sample exists")
}

/// The recorded `--trace` Chrome-timeline sample (the machine output
/// parsed into `link_trace_span` events).
#[must_use]
pub fn recorded_trace() -> Vec<u8> {
    std::fs::read(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/pgr_trace_v1.json"))
        .expect("the recorded trace sample exists")
}

/// Writes the `-dependency_info` binary record pgr writes (the RECORDED
/// REAL layout, pgr-core `dep_info.rs::render`): the `0x00` opcode byte,
/// the linker-version string, NUL — then one `(opcode, path, NUL)` row
/// per entry, sorted by `(opcode, path)` — `0x10` every file the link
/// read, `0x11` the probed-but-missing candidates, `0x40` the outputs.
#[must_use]
pub fn dependency_info_record(
    linker_version: &str,
    inputs: &[&str],
    missing: &[&str],
    outputs: &[&str],
) -> Vec<u8> {
    let mut record = Vec::new();
    // The version row: opcode byte, version string, terminating NUL.
    record.push(0x00);
    record.extend_from_slice(linker_version.as_bytes());
    record.push(b'\0');
    // The entry rows, sorted by (opcode, path) per the pgr contract.
    let mut rows: Vec<(u8, &str)> = Vec::new();
    rows.extend(inputs.iter().map(|path| (0x10, *path)));
    rows.extend(missing.iter().map(|path| (0x11, *path)));
    rows.extend(outputs.iter().map(|path| (0x40, *path)));
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    for (kind, path) in rows {
        record.push(kind);
        record.extend_from_slice(path.as_bytes());
        record.push(b'\0');
    }
    record
}

/// The scripted pgr artifacts: the machine-readable outputs a link run
/// with full [`PgrLinkOptions`] leaves behind — the `--time-json` report
/// line on STDOUT, the `--trace` timeline and the `-dependency_info`
/// record for the pin request's declared inputs.
pub struct PgrArtifacts {
    /// The `--time-json` bytes riding the tool's stdout (the recorded
    /// report line).
    pub time_json: Vec<u8>,
    /// The `--trace` bytes written at the options' trace path.
    pub trace: Vec<u8>,
    /// The `-dependency_info` bytes written at the request's
    /// dependency-info path.
    pub dependency_info: Vec<u8>,
}

impl PgrArtifacts {
    /// The recorded sample artifacts: parseable by the HM-27 decoders,
    /// carrying the declared-input dependency record.
    #[must_use]
    pub fn recorded() -> Self {
        PgrArtifacts {
            time_json: recorded_time_json(),
            trace: recorded_trace(),
            dependency_info: dependency_info_record(
                "pgr (Peregrine) 0.22.0",
                &["build/obj/libfootbar.a", "build/obj/main.o"],
                &[],
                &["build/bin/app"],
            ),
        }
    }

    /// Unparseable payloads for the typed-refusal tests (HBR-0710/0713).
    #[must_use]
    pub fn garbage() -> Self {
        PgrArtifacts {
            time_json: b"this is not a time-json payload".to_vec(),
            trace: b"this is not a trace payload".to_vec(),
            dependency_info: dependency_info_record(
                "pgr (Peregrine) 1.2.3",
                &["x.o"],
                &[],
                &["out"],
            ),
        }
    }
}

/// Renders the journal payload of every event whose kind is in `kinds`:
/// the parsed entry minus the three envelope keys (`schema`, `ts_ms`,
/// `build_id` — the wall-clock parts), serialized with sorted keys, one
/// line per event. Deterministic, so goldens can pin event payloads.
#[must_use]
pub fn render_payload_events(events: &[serde_json::Value], kinds: &[&str]) -> String {
    let mut rendered = Vec::new();
    for event in events {
        let kind = event["kind"].as_str().unwrap_or_default();
        if !kinds.contains(&kind) {
            continue;
        }
        let mut payload = event.clone();
        if let Some(map) = payload.as_object_mut() {
            map.remove("schema");
            map.remove("ts_ms");
            map.remove("build_id");
        }
        rendered.push(serde_json::to_string(&payload).expect("payload serializes"));
    }
    let mut out = rendered.join("\n");
    if !out.is_empty() {
        out.push('\n');
    }
    out
}

/// A [`LinkSession`] whose peregrine backend carries the HM-27
/// [`PgrLinkOptions`] (the cache lane, the verify gate, the machine
/// outputs, the strict face and the pin).
pub fn session_with_options(
    common: &Common,
    key_config: LinkKeyConfig,
    options: PgrLinkOptions,
) -> LinkSession<'_> {
    LinkSession {
        ld64: Ld64Linker::new(
            common.ld_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
        ),
        peregrine: Some(PeregrineLinker::with_options(
            common.pgr_path(),
            common.root.clone(),
            Arc::clone(&common.driver) as Arc<dyn ToolDriver>,
            options,
        )),
        journal: &common.journal,
        key_config,
    }
}

/// What a setup variant adds beyond the standard steps.
enum SetupExtra {
    /// Nothing beyond the standard script.
    None,
    /// The HM-27 pgr artifacts, created by every pgr link step (the
    /// time-report line rides the tool's stdout; the trace and the
    /// dependency record are written beside the image).
    Artifacts(PgrArtifacts),
    /// A scripted `pgr-verify --strict` step with the given exit.
    Strict(i32),
}

/// The standard environment with a custom pgr version line and one
/// extra: the version, artifacts and strict variants all delegate here.
fn setup_full(
    label: &str,
    pgr_green: bool,
    version_stdout: &str,
    outputs: impl Fn(&Path) -> Vec<(PathBuf, Vec<u8>)>,
    extra: &SetupExtra,
) -> Common {
    let root = scratch(label);
    let ld = ld_path(&root);
    let pgr = pgr_path(&root);
    // The HM-49 capability gate scans the request's real input bytes on
    // every peregrine-driven link: the request inputs are written as
    // real Mach-O objects (no LC_LINKER_OPTION entries).
    std::fs::create_dir_all(root.join("build/obj")).expect("object dir creatable");
    std::fs::write(
        root.join("build/obj/main.o"),
        hbr_fixtures::macho_object(b"hm27 main.o bytes").expect("fixture fits"),
    )
    .expect("input object writable");
    std::fs::write(
        root.join("build/obj/libfootbar.a"),
        hbr_fixtures::macho_object(b"hm27 libfootbar.a bytes").expect("fixture fits"),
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
            version_stdout.as_bytes().to_vec(),
            b"probe failed".to_vec(),
        ),
    ));
    // The optional strict face: a pgr-verify sibling driven against the
    // probe's fixture-link output.
    if let SetupExtra::Strict(exit) = &extra {
        let pgr_verify = pgr.with_file_name("pgr-verify");
        steps.push(ScriptStep::new(
            &[
                pgr_verify.display().to_string().as_str(),
                "--strict",
                "build/probe/peregrine/linked.out",
            ],
            ToolResponse::plain(
                *exit,
                b"no issues\n".to_vec(),
                b"strict verifier failed".to_vec(),
            ),
        ));
    }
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
        // The scripted pgr step: the stdout carries the time-report
        // line + the human summary (the recorded stdout shape) under
        // the artifacts variant; the trace and the dependency record
        // are written beside the linked image.
        let pgr_step = match &extra {
            SetupExtra::Artifacts(artifacts) => {
                // The recorded stdout shape: the report line first, the
                // human summary second (the shape `time_json_line`
                // parses).
                let mut stdout = artifacts.time_json.clone();
                stdout.extend_from_slice(
                    b"pgr: wrote out (49792 bytes, entryoff 0x318, 0 fixup slot(s))\n",
                );
                ScriptStep::new(
                    &[
                        pgr.display().to_string().as_str(),
                        "-o",
                        output_rel.as_str(),
                    ],
                    ToolResponse::plain(0, stdout, Vec::new()),
                )
            }
            .creates(path.clone(), bytes)
            .creates(root.join("build/pgr/trace.json"), artifacts.trace.clone())
            .creates(
                root.join("build/bin/app.depend-info"),
                artifacts.dependency_info.clone(),
            ),
            SetupExtra::None | SetupExtra::Strict(_) => ScriptStep::new(
                &[
                    pgr.display().to_string().as_str(),
                    "-o",
                    output_rel.as_str(),
                ],
                ToolResponse::plain(0, Vec::new(), Vec::new()),
            )
            .creates(path.clone(), bytes),
        };
        steps.push(pgr_step);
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

/// The standard output set (the plain-link and verify outputs, plus both
/// probe outputs).
fn standard_outputs(root: &Path) -> Vec<(PathBuf, Vec<u8>)> {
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
}

/// The standard environment whose fake pgr answers `--version` with a
/// custom line (the pin-drift and upstream-gap variants).
pub fn setup_with_version(label: &str, pgr_green: bool, version_stdout: &str) -> Common {
    setup_full(
        label,
        pgr_green,
        version_stdout,
        standard_outputs,
        &SetupExtra::None,
    )
}

/// The standard environment plus a `peregrine.lock` pin file with the
/// given version line.
pub fn setup_with_pin(label: &str, pgr_green: bool, pinned_version: &str) -> Common {
    let common = setup_full(
        label,
        pgr_green,
        "pgr (Peregrine) 0.22.0\n",
        standard_outputs,
        &SetupExtra::None,
    );
    std::fs::write(
        common.root.join("peregrine.lock"),
        format!("{pinned_version}\n"),
    )
    .expect("pin file writable");
    common
}

/// The standard environment plus the HM-27 pgr artifacts created by
/// every pgr link step.
pub fn setup_artifacts(label: &str, pgr_green: bool, artifacts: &PgrArtifacts) -> Common {
    let owned = PgrArtifacts {
        time_json: artifacts.time_json.clone(),
        trace: artifacts.trace.clone(),
        dependency_info: artifacts.dependency_info.clone(),
    };
    setup_full(
        label,
        pgr_green,
        "pgr (Peregrine) 0.22.0\n",
        standard_outputs,
        &SetupExtra::Artifacts(owned),
    )
}

/// The standard environment plus a scripted `pgr-verify --strict`
/// sibling answering with the given exit code. The sibling binary file
/// exists (the driver simulates it), so the strict gate's pre-check
/// passes and the scripted step answers for it.
pub fn setup_strict(label: &str, pgr_green: bool, verify_exit: i32) -> Common {
    let common = setup_full(
        label,
        pgr_green,
        "pgr (Peregrine) 0.22.0\n",
        standard_outputs,
        &SetupExtra::Strict(verify_exit),
    );
    let pgr_verify = common.pgr.with_file_name("pgr-verify");
    if let Some(parent) = pgr_verify.parent() {
        std::fs::create_dir_all(parent).expect("tools dir creatable");
    }
    std::fs::write(&pgr_verify, b"#!/bin/sh\n# the fake pgr-verify sibling\n")
        .expect("pgr-verify stub writable");
    common
}
