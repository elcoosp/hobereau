//! The T3/T4 lane wiring pins (`milestones/HM-106.md` A5, HM-102 A1,
//! HM-39 A3): the nightly macOS workflow steps a milestone's open pin
//! rides must actually execute every piece the pin needs — the test
//! bodies, the shell scripts the pins name, and the binaries the scripts
//! spawn. A lane that exports the environment a script requires without
//! invoking the script (or without building the binary the script spawns)
//! would report the pin as "wired" while its live half never runs, so the
//! wiring itself is pinned here over the real workflow files (the
//! `oracle.rs` workflow-assertion pattern).
//!
//! The lane-failure observability is pinned too: the nightly lanes have
//! failed runner-side (exit 101) with their step logs visible only to
//! signed-in users, so every macos job must capture the diagnostics of a
//! failed step into `$GITHUB_STEP_SUMMARY` (public on the run page) — the
//! P7 "observability is an API" principle applied to the repository's own
//! CI.

use std::path::{Path, PathBuf};

/// The repository root: this test lives at `xtask/tests/`, so the
/// workspace root is one level up from the crate manifest's parent.
fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .map(Path::to_path_buf)
        .expect("crate lives inside the workspace")
}

fn workflow(name: &str) -> String {
    std::fs::read_to_string(repo_root().join(".github/workflows").join(name))
        .unwrap_or_else(|error| panic!("the {name} workflow exists: {error}"))
}

/// HM-106 A5, quoted verbatim from `milestones/HM-106.md`:
///
/// > "T3: sourcekit-lsp opened on the corpus sample serves diagnostics
/// > and go-to-definition across modules with hobereau as the build
/// > server."
///
/// The A5 test body (`crates/hbr-bsp/tests/hm106_pins.rs::a5_...`) is
/// only the harness half: the live conversation is the shell lane
/// `tools/bsp/record-session.sh`, which the milestone's progress log
/// calls "wired in `.github/workflows/macos.yml`". The pin holds only if
/// the workflow (a) builds the server binary the script spawns, (b)
/// exports both environment variables the script requires, and (c)
/// actually invokes the script — not just the test.
#[test]
fn hm106_a5_lane_invokes_the_live_conversation_script() {
    let workflow = workflow("macos.yml");
    let bsp = workflow
        .split("BSP session")
        .nth(1)
        .expect("the macOS workflow carries the HM-106 BSP session step");
    assert!(
        bsp.contains("tools/bsp/record-session.sh"),
        "the BSP session step invokes the live conversation script: {bsp}"
    );
    assert!(
        bsp.contains("cargo build -p hbr-cli"),
        "the BSP session step builds the `hobereau` server binary the \
         script spawns (nothing earlier in the lane builds \
         `target/debug/hobereau`): {bsp}"
    );
    for variable in ["HBR_CORPUS_ROOT", "HBR_BSP_SERVER"] {
        assert!(
            bsp.contains(variable),
            "the BSP session step exports {variable} (the script requires it)"
        );
    }
}

/// The contract `tools/bsp/record-session.sh` pins, so the workflow step
/// above cannot drift away from it: the script refuses honestly when the
/// corpus root or the server argv is missing and when sourcekit-lsp is
/// not on PATH (never a silent skip), and it asserts the live answers
/// carry no unresolved `@repo`/`@sdk` anchors — the A5 assertion the
/// harness half mirrors.
#[test]
fn the_bsp_script_refuses_honestly_and_pins_the_resolved_argv() {
    let script = std::fs::read_to_string(repo_root().join("tools/bsp/record-session.sh"))
        .expect("the HM-106 live-conversation script exists");
    for variable in ["HBR_CORPUS_ROOT", "HBR_BSP_SERVER"] {
        assert!(
            script.contains(&format!("${{{variable}:?")),
            "the script refuses honestly without {variable}"
        );
    }
    assert!(
        script.contains("command -v sourcekit-lsp"),
        "the script refuses honestly when sourcekit-lsp is not on PATH"
    );
    assert!(
        script.contains("\"the live server hung up before answering every request\""),
        "the script fails loudly when the server dies mid-conversation"
    );
    assert!(
        script.contains("\"@repo\" not in text and \"@sdk\" not in text"),
        "the script asserts the live argv resolves the hermeticity anchors (A5)"
    );
}

/// HM-102 A1, quoted verbatim from `milestones/HM-102.md`:
///
/// > "For the fixture app the pre-signature binary digest from a Linux
/// > host equals the macOS host's (T4 comparison job)."
///
/// and HM-39 A3's lane (the macOS oracle captures): the nightly macos
/// jobs failed runner-side for eleven consecutive nights (macos-corpus
/// 0/12, linux-ship-t4 0/5, exit 101) with the step logs visible only to
/// signed-in users, so nobody could diagnose them. Every macos job must
/// therefore (a) tee the output of the steps that have failed into files
/// and (b) append the captured diagnostics to `$GITHUB_STEP_SUMMARY`
/// under `if: failure()` — the run page's public section.
#[test]
fn the_macos_lanes_capture_failure_diagnostics_into_the_public_summary() {
    for (name, step_marker) in [
        ("macos.yml", "Install pinned toolchain"),
        ("linux-ship-t4.yml", "Install pinned toolchain"),
    ] {
        let workflow = workflow(name);
        assert!(
            workflow.contains("if: failure()"),
            "the {name} job appends failure diagnostics to the public \
             step summary"
        );
        assert!(
            workflow.contains("$GITHUB_STEP_SUMMARY"),
            "the {name} failure diagnostics land in the step summary \
             (public on the run page)"
        );
        let install = workflow
            .split(step_marker)
            .nth(1)
            .expect("the workflow carries the toolchain install step");
        assert!(
            install.contains("tee"),
            "the {name} toolchain install tees its output to a log file \
             the diagnostics step can print"
        );
    }
    // The digest test step is the step the linux-ship-t4 macOS job
    // failed in (exit 101 at ~1m15s — before any artifact existed), so
    // its output must be captured too.
    let workflow = workflow("linux-ship-t4.yml");
    let reference = workflow
        .split("The reference pre-signature digest")
        .nth(1)
        .expect("the lane carries the reference digest step");
    assert!(
        reference.contains("tee"),
        "the reference digest test tees its output to the diagnostics log"
    );
}
