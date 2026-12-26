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

/// The text of the workflow step named by `marker` (from the marker's
/// first occurrence to the next `- name:` line, or the file end): the
/// `oracle.rs` workflow-assertion pattern scoped to ONE step, so an
/// `if:` condition asserted here cannot be satisfied by another step's
/// condition further down the file.
fn step_after(workflow: &str, marker: &str) -> String {
    let rest = workflow
        .split(marker)
        .nth(1)
        .unwrap_or_else(|| panic!("the workflow carries the {marker:?} step"));
    let end = rest.find("\n      - name:").unwrap_or(rest.len());
    rest[..end].to_owned()
}

/// HM-39 A3, quoted verbatim from `milestones/HM-39.md`:
///
/// > "Captures record Xcode version, build number and SDK version and
/// > refresh with one command."
///
/// The one command (`cargo xtask oracle refresh`) runs only on the
/// nightly macOS job — a Linux host cannot run `xcodebuild` (C.7) — so
/// the captures and the parity enforcement live there. But the oracle
/// steps sit AFTER the compatibility scoreboard step whose first run
/// over the expanded corpus is EXPECTED to red (the `report --check`
/// ratchet's bite, per the step's own comment) and carry no `if:`
/// condition, so GitHub Actions skips them on every expected-red night
/// and the HM-39 T3 capture half is unreachable — the captures land
/// only when a fully green night happens, which the expected-red
/// scoreboard makes impossible. The pin: the refresh/diff steps carry
/// `if: ${{ !cancelled() }}` (a failing diff still fails the job, so
/// the ratchet keeps its bite), their output is teed into the
/// `$RUNNER_TEMP/hbr-lane-*.log` files the failure-diagnostics step
/// tails, and the upload step keeps `if: always()` so the fresh
/// captures land as artifacts for the human commit even on a red
/// night.
#[test]
fn hm39_a3_settings_oracle_steps_run_whenever_the_job_is_not_cancelled() {
    let workflow = workflow("macos.yml");
    for (marker, command, log) in [
        (
            "Settings oracle — capture the pinned tuples (HM-39)",
            "cargo xtask oracle refresh",
            "hbr-lane-oracle-refresh.log",
        ),
        (
            "Settings oracle — enforce the parity diff (HM-39 A1/A2)",
            "cargo xtask oracle diff --json",
            "hbr-lane-oracle-diff.log",
        ),
    ] {
        let step = step_after(&workflow, marker);
        assert!(
            step.contains("if: ${{ !cancelled() }}"),
            "the {command} step runs whenever the job is not cancelled — \
             without the condition GitHub Actions skips it behind the \
             expected-red scoreboard step and the HM-39 captures are \
             unreachable: {step}"
        );
        assert!(
            step.contains(command),
            "the HM-39 capture step runs the real oracle command \
             ({command}), not a stand-in"
        );
        assert!(
            step.contains(&format!("tee \"$RUNNER_TEMP/{log}\"")),
            "the {command} step tees its output into the log the \
             failure-diagnostics step tails: {step}"
        );
    }
    let upload = step_after(&workflow, "Upload the settings-oracle captures");
    assert!(
        upload.contains("tools/oracle/captures/"),
        "the settings-oracle upload lists the captures directory"
    );
    assert!(
        upload.contains("tools/oracle/ratchet.json"),
        "the settings-oracle upload lists the ratchet file (the fresh \
         captures and the shrunk ratchet are the human-commit material)"
    );
    assert!(
        upload.contains("if: always()"),
        "the settings-oracle upload keeps if: always() so the captures \
         land as artifacts even on a red night"
    );
}

/// HM-62 A2, quoted verbatim from `milestones/HM-62.md`:
///
/// > "With xcodebuild configured for the proxy (T3), a second clean build
/// > reports compile-cache hits served by the proxy."
///
/// and HM-62 A3: "Entries written by one checkout root are served to
/// another as far as the compiler's keys allow, measured and documented."
///
/// The A2/A3 T3 bodies live in `crates/hbr-casproxy/tests/hm62_t3.rs` as
/// `#[cfg(feature = "corpus")] #[ignore]` tests (ARCHITECTURE A.12: the
/// per-crate `corpus`-feature tier runs in the nightly macOS job only).
/// But `cargo test --workspace --features …` COMPILES the gated bodies out
/// unless the tier's feature list enables `hbr-casproxy/corpus` — the
/// same reachability defect the HM-39/HM-40 pins fixed for the capture
/// steps, one layer down: bodies the lane never compiles are bodies the
/// lane never runs, and a progress log calling them "wired" would be
/// drift. The pin: the T3 tier's `--features` list carries
/// `hbr-casproxy/corpus` (the HM-33-pinned prefix substring stays
/// intact — `xtask/tests/corpus.rs` pins it), the tier runs `--ignored`,
/// and the body file exists with both pin quotes verbatim — the
/// missing-body drift (c) can never re-land silently.
#[test]
fn hm62_a2_a3_t3_tier_enables_the_casproxy_corpus_feature() {
    let workflow = workflow("macos.yml");
    let tier = step_after(&workflow, "T3 tier");
    assert!(
        tier.contains("-- --ignored"),
        "the T3 tier runs the ignored corpus-feature tests: {tier}"
    );
    assert!(
        tier.contains("--features xtask/corpus,hbr-link/corpus,hbr-compile/corpus"),
        "the HM-33-pinned prefix substring stays intact (xtask/tests/\
         corpus.rs pins it): {tier}"
    );
    assert!(
        tier.contains("hbr-casproxy/corpus"),
        "the T3 tier enables hbr-casproxy/corpus — without it the HM-62 \
         A2/A3 bodies compile out and the tier never runs them: {tier}"
    );
    let body = std::fs::read_to_string(repo_root().join("crates/hbr-casproxy/tests/hm62_t3.rs"))
        .unwrap_or_else(|error| panic!("the HM-62 A2/A3 T3 bodies exist: {error}"));
    // The pins verbatim, compared whitespace-normalized after stripping
    // the doc-comment markers: the doc comments wrap the quotes across
    // lines (the house doc-comment style), the wording may not drift.
    let stripped = body
        .replace("//! ", " ")
        .replace("//!", "")
        .replace("/// ", " ")
        .replace("///", "");
    let body_flat = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    for quoted in [
        "With xcodebuild configured for the proxy (T3), a second clean build",
        "Entries written by one checkout root are served to another",
    ] {
        let flat = quoted.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            body_flat.contains(&flat),
            "the HM-62 T3 body file quotes the pin verbatim: {quoted:?}"
        );
    }
    for marker in ["#[cfg(feature = \"corpus\")]", "#[ignore"] {
        assert!(
            body.contains(marker),
            "the HM-62 T3 body file carries {marker} (the corpus gate and \
             the ignore)"
        );
    }
}

/// HM-40 A1, quoted verbatim from `milestones/HM-40.md`:
///
/// > "A recorded oracle for the SwiftPM sample and one pbxproj sample
/// > is checked in with Xcode version stamps."
///
/// The recording rides the same nightly macOS job and the same
/// one-command pattern as HM-39 (`cargo xtask argv-oracle refresh` over
/// the real xcodebuild, the llbuild ingestion in
/// `crates/hbr-exec/src/manifest.rs` landed) — and it sits behind the
/// SAME expected-red scoreboard step with no `if:` condition, so the
/// argv captures are unreachable for the identical reason. The pin is
/// the same contract as the HM-39 one: the argv-oracle refresh/diff
/// steps carry `if: ${{ !cancelled() }}`, tee their output into the
/// `$RUNNER_TEMP/hbr-lane-*.log` files the failure-diagnostics step
/// tails, and the upload step keeps `if: always()` for the
/// human-commit material.
#[test]
fn hm40_a1_argv_oracle_steps_run_whenever_the_job_is_not_cancelled() {
    let workflow = workflow("macos.yml");
    for (marker, command, log) in [
        (
            "Argv oracle — capture the pinned tuples (HM-40)",
            "cargo xtask argv-oracle refresh",
            "hbr-lane-argv-oracle-refresh.log",
        ),
        (
            "Argv oracle — enforce the conformance diff (HM-40 A2/A3)",
            "cargo xtask argv-oracle diff --json",
            "hbr-lane-argv-oracle-diff.log",
        ),
    ] {
        let step = step_after(&workflow, marker);
        assert!(
            step.contains("if: ${{ !cancelled() }}"),
            "the {command} step runs whenever the job is not cancelled — \
             without the condition GitHub Actions skips it behind the \
             expected-red scoreboard step and the HM-40 captures are \
             unreachable: {step}"
        );
        assert!(
            step.contains(command),
            "the HM-40 capture step runs the real argv-oracle command \
             ({command}), not a stand-in"
        );
        assert!(
            step.contains(&format!("tee \"$RUNNER_TEMP/{log}\"")),
            "the {command} step tees its output into the log the \
             failure-diagnostics step tails: {step}"
        );
    }
    let upload = step_after(&workflow, "Upload the argv-oracle captures");
    assert!(
        upload.contains("tools/argv-oracle/captures/"),
        "the argv-oracle upload lists the captures directory"
    );
    assert!(
        upload.contains("tools/argv-oracle/ratchet.json"),
        "the argv-oracle upload lists the ratchet file (the fresh \
         captures and the shrunk ratchet are the human-commit material)"
    );
    assert!(
        upload.contains("if: always()"),
        "the argv-oracle upload keeps if: always() so the captures land \
         as artifacts even on a red night"
    );
}

/// HM-106 A5, quoted verbatim from `milestones/HM-106.md`:
///
/// > "T3: sourcekit-lsp opened on the corpus sample serves diagnostics
/// > and go-to-definition across modules with hobereau as the build
/// > server."
///
/// The live half rides the `BSP session` step — which sits AFTER the
/// compatibility scoreboard step whose first run over the expanded corpus
/// is EXPECTED to red (the step's own comment) and carries no `if:`
/// condition, so GitHub Actions skips it on every expected-red night: the
/// same reachability defect the HM-39/HM-40 pins fixed for the oracle
/// captures, one step later in the lane. The pin: the BSP session step
/// carries `if: ${{ !cancelled() }}` (a failing BSP half still fails the
/// job — the ratchet keeps its bite) and every command it runs is teed
/// into the `$RUNNER_TEMP/hbr-lane-*.log` files the failure-diagnostics
/// step tails.
#[test]
fn hm106_t3_bsp_session_step_runs_whenever_the_job_is_not_cancelled() {
    let workflow = workflow("macos.yml");
    let step = step_after(&workflow, "BSP session");
    assert!(
        step.contains("if: ${{ !cancelled() }}"),
        "the BSP session step runs whenever the job is not cancelled — \
         without the condition GitHub Actions skips it behind the \
         expected-red scoreboard step and the HM-106 live half is \
         unreachable: {step}"
    );
    for log in [
        "hbr-lane-bsp-build.log",
        "hbr-lane-bsp-harness.log",
        "hbr-lane-bsp-live.log",
    ] {
        assert!(
            step.contains(&format!("tee \"$RUNNER_TEMP/{log}\"")),
            "the BSP session step tees {log} into the log the \
             failure-diagnostics step tails"
        );
    }
}

/// HM-102 A1, quoted verbatim from `milestones/HM-102.md`:
///
/// > "For the fixture app the pre-signature binary digest from a Linux
/// > host equals the macOS host's (T4 comparison job)."
///
/// The macos-reference digest step set `HBR_SDK_ROOT` as a STEP-LEVEL
/// `env:` with the LITERAL string `$(xcrun --sdk iphoneos
/// --show-sdk-path)` — GitHub Actions never shell-expands env values, so
/// the in-process test read the literal `$(xcrun …)` string, the typed
/// SDK-root refusal fired and the job died exit 101 (the linux-ship-t4
/// 0/5 lane's root cause, provable without runner logs; the in-step
/// `$GITHUB_ENV` exports apply only to SUBSEQUENT steps). The pin: the
/// digest step carries no step-level env block, and the run script itself
/// computes and exports BOTH variables — the SDK root through real
/// command substitution, the digest path through the Actions template —
/// BEFORE the `cargo test` invocation reads them in-process.
#[test]
fn hm102_a1_the_macos_reference_digest_step_expands_the_sdk_root_in_the_script() {
    let workflow = workflow("linux-ship-t4.yml");
    let step = step_after(&workflow, "The reference pre-signature digest");
    assert!(
        !step.contains("HBR_SDK_ROOT: $(xcrun"),
        "the digest step carries no step-level env literal — GitHub \
         Actions never shell-expands env values and the in-process test \
         would read the literal $(xcrun …) string (the 0/5 lane's root \
         cause): {step}"
    );
    assert!(
        step.contains("HBR_SDK_ROOT=\"$(xcrun --sdk iphoneos --show-sdk-path)\""),
        "the run script computes the SDK root through real command \
         substitution: {step}"
    );
    assert!(
        step.contains("HBR_REFERENCE_DIGEST=\"${{ runner.temp }}/macos-reference.digest\""),
        "the run script computes the digest path through the Actions \
         template: {step}"
    );
    let script = step
        .split("run: |")
        .nth(1)
        .expect("the digest step runs a script");
    let test_at = script
        .find("cargo test")
        .expect("the digest step runs the digest test");
    let (prep, _) = script.split_at(test_at);
    for exported in ["export HBR_SDK_ROOT", "export HBR_REFERENCE_DIGEST"] {
        assert!(
            prep.contains(exported),
            "{exported} happens BEFORE the cargo test invocation — the \
             in-process test reads the process env, and the $GITHUB_ENV \
             exports apply only to subsequent steps: {prep}"
        );
    }
}

/// HM-80 A1/A3, quoted verbatim from `milestones/HM-80.md`:
///
/// > **A1** "A binary signed with a PKCS#12 identity verifies against its
/// > embedded certificate chain without Keychain access (T2 with a test
/// > CA; T3 against codesign --verify)."
///
/// and A3: "The designated requirement compiles to the same blob as
/// codesign for the standard templates (golden from recorded codesign)."
///
/// The T3 bodies (the A1 codesign-oracle seal, the A3 recorded-codesign
/// designated-requirement parity, the real-TSA network lane the progress
/// log names) live in `crates/hbr-sign/tests/hm80_pins.rs` as
/// `#[cfg(feature = "corpus")] #[ignore]` tests (ARCHITECTURE A.12: the
/// per-crate `corpus` tier runs in the nightly macOS job only). But
/// `cargo test --workspace --features …` COMPILES the gated bodies out
/// unless the tier's feature list enables `hbr-sign/corpus` — the same
/// reachability defect the HM-62 pin fixed for hbr-casproxy, one layer
/// down: bodies the lane never compiles are bodies the lane never runs,
/// and the progress log calling the T3 halves "macOS-CI-gated" without a
/// body to gate was drift. The pin: the T3 tier's `--features` list
/// carries `hbr-sign/corpus` (the HM-33-pinned prefix substring stays
/// intact — `xtask/tests/corpus.rs` pins it), the tier runs `--ignored`,
/// and the body file exists with the T3-clause quotes verbatim, the
/// corpus gate + ignore markers, and the three body functions the
/// milestone's open T3 halves name.
#[test]
fn hm80_t3_codesign_oracle_bodies_ride_the_macos_corpus_lane() {
    let workflow = workflow("macos.yml");
    let tier = step_after(&workflow, "T3 tier");
    assert!(
        tier.contains("-- --ignored"),
        "the T3 tier runs the ignored corpus-feature tests: {tier}"
    );
    assert!(
        tier.contains("--features xtask/corpus,hbr-link/corpus,hbr-compile/corpus"),
        "the HM-33-pinned prefix substring stays intact (xtask/tests/\
         corpus.rs pins it): {tier}"
    );
    assert!(
        tier.contains("hbr-sign/corpus"),
        "the T3 tier enables hbr-sign/corpus — without it the HM-80 A1/A3 \
         bodies compile out and the tier never runs them: {tier}"
    );
    let body = std::fs::read_to_string(repo_root().join("crates/hbr-sign/tests/hm80_pins.rs"))
        .unwrap_or_else(|error| panic!("the HM-80 T3 bodies exist: {error}"));
    // The pins verbatim, whitespace-normalized after stripping the
    // doc-comment markers (the doc comments wrap the quotes across
    // lines — the wording may not drift; the `>` continuation markers
    // are formatting, not part of the quoted text).
    let stripped = body
        .replace("//! ", " ")
        .replace("//!", "")
        .replace("/// ", " ")
        .replace("///", "")
        .replace('>', " ");
    let body_flat = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    for quoted in [
        "T2 with a test CA; T3 against codesign --verify",
        "the same blob as codesign for the standard templates",
    ] {
        let flat = quoted.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            body_flat.contains(&flat),
            "the HM-80 T3 body file quotes the pin verbatim: {quoted:?}"
        );
    }
    for marker in ["#[cfg(feature = \"corpus\")]", "#[ignore"] {
        assert!(
            body.contains(marker),
            "the HM-80 T3 body file carries {marker} (the corpus gate and \
             the ignore)"
        );
    }
    for body_fn in [
        "a1_t3_codesign_verify_strict_accepts_the_pkcs12_identity_seal",
        "a3_t3_recorded_codesign_designated_requirement_parity",
        "t3_real_tsa_network_lane_stamps_the_cms",
    ] {
        assert!(
            body.contains(&format!("fn {body_fn}")),
            "the HM-80 T3 body file carries the {body_fn} body — the \
             missing-body drift (the progress log claimed the T3 halves \
             were macOS-CI-gated while no body existed) can never re-\
             land silently"
        );
    }
}

/// HM-86 A2/A3, quoted verbatim from `milestones/HM-86.md`:
///
/// > **A2** "A flat .pkg built in Rust is accepted by pkgutil
/// > --check-signature and installer (T3)."
///
/// and A3: "DMG creation records a content-tree digest of the mounted
/// image and verify compares tree digests."
///
/// The T3 bodies (the real `pkgutil --check-signature` + `installer`
/// acceptance over the Rust-built signed pkg, the real `hdiutil`
/// create/attach/detach round with the content-tree digest verified
/// over the mounted image) live in `crates/hbr-dist/tests/hm86_pins.rs`
/// as `#[cfg(feature = "corpus")] #[ignore]` tests (ARCHITECTURE A.12).
/// But `cargo test --workspace --features …` COMPILES the gated bodies
/// out unless the tier's feature list enables `hbr-dist/corpus` — the
/// same reachability defect the HM-62/HM-80 pins fixed for their crates:
/// bodies the lane never compiles are bodies the lane never runs, and
/// the milestone's Status row ("A2's pkgutil/installer acceptance and
/// A3's hdiutil/mounted-image half stay the macOS T3 lane") named a lane
/// that carried no bodies. The pin: the T3 tier's `--features` list
/// carries `hbr-dist/corpus` (the HM-33-pinned prefix substring stays
/// intact — `xtask/tests/corpus.rs` pins it), the tier runs `--ignored`,
/// and the body file exists with the pin quotes verbatim, the corpus
/// gate + ignore markers, and the two body functions the open T3 halves
/// name.
#[test]
fn hm86_a2_a3_t3_pkg_and_dmg_bodies_ride_the_macos_corpus_lane() {
    let workflow = workflow("macos.yml");
    let tier = step_after(&workflow, "T3 tier");
    assert!(
        tier.contains("-- --ignored"),
        "the T3 tier runs the ignored corpus-feature tests: {tier}"
    );
    assert!(
        tier.contains("--features xtask/corpus,hbr-link/corpus,hbr-compile/corpus"),
        "the HM-33-pinned prefix substring stays intact (xtask/tests/\
         corpus.rs pins it): {tier}"
    );
    assert!(
        tier.contains("hbr-dist/corpus"),
        "the T3 tier enables hbr-dist/corpus — without it the HM-86 A2/A3 \
         bodies compile out and the tier never runs them: {tier}"
    );
    let body = std::fs::read_to_string(repo_root().join("crates/hbr-dist/tests/hm86_pins.rs"))
        .unwrap_or_else(|error| panic!("the HM-86 T3 bodies exist: {error}"));
    // The pins verbatim, whitespace-normalized after stripping the
    // doc-comment markers (the doc comments wrap the quotes across
    // lines — the wording may not drift; the `>` continuation markers
    // are formatting, not part of the quoted text).
    let stripped = body
        .replace("//! ", " ")
        .replace("//!", "")
        .replace("/// ", " ")
        .replace("///", "")
        .replace('>', " ");
    let body_flat = stripped.split_whitespace().collect::<Vec<_>>().join(" ");
    for quoted in [
        "A flat .pkg built in Rust is accepted by pkgutil --check-signature and installer",
        "DMG creation records a content-tree digest of the mounted image",
    ] {
        let flat = quoted.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            body_flat.contains(&flat),
            "the HM-86 T3 body file quotes the pin verbatim: {quoted:?}"
        );
    }
    for marker in ["#[cfg(feature = \"corpus\")]", "#[ignore"] {
        assert!(
            body.contains(marker),
            "the HM-86 T3 body file carries {marker} (the corpus gate and \
             the ignore)"
        );
    }
    for body_fn in [
        "a2_t3_pkgutil_check_signature_and_installer_accept_the_rust_pkg",
        "a3_t3_hdiutil_mounted_image_tree_digest_verifies",
    ] {
        assert!(
            body.contains(&format!("fn {body_fn}")),
            "the HM-86 T3 body file carries the {body_fn} body — the \
             missing-body drift (the Status row named a macOS T3 lane \
             that carried no bodies) can never re-land silently"
        );
    }
}

/// HM-33 A2, quoted verbatim from `milestones/HM-33.md`:
///
/// > "Every corpus entry pins a commit SHA and a tool-version expectation;
/// > unpinned entries fail manifest validation."
///
/// The A2 pin's provenance half is proven in code by
/// `xtask/tests/corpus.rs::the_checked_in_manifest_pins_the_real_swiftpm_sample`,
/// which computes the sample's last-touching workspace commit with
/// `git log -1 -- examples/hello-macos` through the `hbr-exec` seam and
/// asserts it equals the manifest's pinned SHA. On a depth-1 checkout the
/// shallow boundary commit has no parent to diff against, so `git log`
/// attributes its whole tree to it and resolves EVERY pathspec to the
/// checked-out HEAD — the pin's computed half degenerates to "whatever
/// commit is HEAD" and the G2 gate exits 101 on the runner (`ci` #245–#256
/// all red at "G2 test", 2026-12-22 16:32 → 2026-12-23 09:19) while
/// full-history session clones pass. The `api-gate` job's checkout already
/// carries `fetch-depth: 0` (its semver leg needs the same history); the
/// `gates` job — whose G2 runs the provenance pin — must check out the
/// full history too, or the lane the board reads as the Linux control
/// group stays red on every push.
#[test]
fn ci_gates_job_checks_out_full_history_for_the_provenance_pin() {
    let workflow = workflow("ci.yml");
    let gates = workflow
        .split("\n  gates:")
        .nth(1)
        .expect("ci.yml carries the gates job");
    let gates = gates
        .split("\n  bench-gate:")
        .next()
        .expect("the gates job block ends at the bench-gate job");
    let checkout = gates
        .split("- uses: actions/checkout@v4")
        .nth(1)
        .expect("the gates job checks out the repository");
    let checkout = checkout.split("- name:").next().unwrap_or(checkout);
    assert!(
        checkout.contains("fetch-depth: 0"),
        "the gates job's checkout carries fetch-depth: 0 — the A2 \
         provenance pin (`git log -1 -- examples/hello-macos`) resolves \
         every pathspec to HEAD on a depth-1 checkout and fails G2 on \
         the runner while full-history clones pass: {checkout}"
    );
}

/// HM-129 A4, quoted verbatim from `milestones/HM-129.md`:
///
/// > "A reference image recipe produces a worker image whose probe
/// > fingerprint equals the declared one (T4)."
///
/// The T4 pin's producer half is the `worker-image-t4` lane
/// (`.github/workflows/worker-image.yml`): it builds the worker +
/// enrollment binaries, runs `packer build` over the reference recipe,
/// and enforces the A4 equality through `recipe_verdict`. The lane never
/// produced a step log until its third nightly: runs #1 (head `caeb543`)
/// and #2 (head `6bde0c2`) were never acquired by a hosted runner, and
/// run #3 (head `edeb100`, 2026-12-24) — the first runner-executed
/// execution in the lane's history — died at the "Install Tart and
/// Packer" step with the public annotation `No available formula or
/// cask with the name "cirruslabs/cli/tart"`: the tap the workflow
/// spells no longer resolves (Tart's documented Homebrew install is
/// `brew install openai/tools/tart` per `tart.run/quick-start`). A lane
/// that cannot install its tool never reaches `packer build`, so the
/// A4 pin stays unwired while the workflow reports "wired". The pin
/// holds only if (a) the install step names a resolvable tap, (b) the
/// dead spelling appears nowhere in the workflow, (c) the recipe's
/// required plugin source names the path the Packer registry serves
/// (`github.com/cirruslabs/tart`, the live integration page), and (d)
/// the checked-in README instructs the same command the workflow runs.
#[test]
fn hm129_a4_worker_image_lane_installs_a_resolvable_tart_tap() {
    let workflow = workflow("worker-image.yml");
    let install = workflow
        .split("- name: Install Tart and Packer")
        .nth(1)
        .expect("worker-image.yml carries the Tart install step");
    let install = install.split("- name:").next().unwrap_or(install);
    assert!(
        install.contains("brew install openai/tools/tart"),
        "the install step resolves Tart through the documented tap \
         (tart.run/quick-start): {install}"
    );
    assert!(
        !workflow.contains("cirruslabs/cli/tart"),
        "the dead `cirruslabs/cli/tart` tap appears nowhere in the \
         workflow (run #3's annotation names it as the lane's only \
         step-executed failure)"
    );
    let recipe = std::fs::read_to_string(repo_root().join("tools/worker-image/recipe.pkr.hcl"))
        .expect("the reference recipe exists");
    assert!(
        recipe.contains("source  = \"github.com/cirruslabs/tart\""),
        "the recipe's required_plugins source names the path the \
         Packer registry serves, so `packer init` resolves"
    );
    let readme = std::fs::read_to_string(repo_root().join("tools/worker-image/README.md"))
        .expect("the worker-image README exists");
    assert!(
        readme.contains("brew install openai/tools/tart"),
        "the README instructs the same resolvable tap the workflow runs"
    );
}

/// HM-129 A4, quoted verbatim: "A reference image recipe produces a
/// worker image whose probe fingerprint equals the declared one (T4)."
///
/// The producer half's documented local invocation and the recipe's own
/// usage comment must spell the enrollment binary where
/// `cargo build --release -p hbr-remote --example worker_enroll` puts
/// it — `target/release/examples/worker_enroll` — exactly what the
/// workflow passes. The README and the recipe comment spelled
/// `target/release/worker_enroll` (the binary's absence makes every
/// documented local `packer build` fail at the upload provisioner),
/// so the pin holds only if the dead spelling appears in neither file
/// and the live one appears in both.
#[test]
fn hm129_a4_the_documented_local_build_spells_the_examples_path() {
    let recipe = std::fs::read_to_string(repo_root().join("tools/worker-image/recipe.pkr.hcl"))
        .expect("the reference recipe exists");
    let readme = std::fs::read_to_string(repo_root().join("tools/worker-image/README.md"))
        .expect("the worker-image README exists");
    let examples_path = "target/release/examples/worker_enroll";
    assert!(
        !recipe.contains("target/release/worker_enroll"),
        "the recipe's usage comment spells the enrollment binary where \
         cargo release examples land"
    );
    assert!(
        !readme.contains("target/release/worker_enroll"),
        "the README's local run block spells the enrollment binary where \
         cargo release examples land"
    );
    assert!(
        recipe.contains(examples_path) && readme.contains(examples_path),
        "both the recipe comment and the README name {examples_path}, \
         the path the workflow's -var passes"
    );
}

/// The attribute lines directly above `marker` (a `fn ...` signature) in
/// `source`, walking upward over the doc comments and attributes.
fn attributes_before<'a>(source: &'a str, marker: &str) -> Vec<&'a str> {
    let lines: Vec<&str> = source.lines().collect();
    let index = lines
        .iter()
        .position(|line| line.contains(marker))
        .unwrap_or_else(|| panic!("the pin {marker} exists"));
    let mut attributes = Vec::new();
    for line in lines[..index].iter().rev() {
        let trimmed = line.trim();
        if trimmed.starts_with("#[") {
            attributes.push(trimmed);
        } else if !trimmed.starts_with("//") && !trimmed.is_empty() {
            break;
        }
    }
    attributes
}

/// HM-102 A1, quoted verbatim from `milestones/HM-102.md`:
///
/// > "For the fixture app the pre-signature binary digest from a Linux
/// > host equals the macOS host's (T4 comparison job)."
///
/// The T4 comparison half must not clobber its own reference: the Linux
/// comparison job ran `cargo test ... -- --ignored` unfiltered, which
/// also matched `a1_t4_the_macos_reference_digest` — a test that ships
/// the app and overwrites `HBR_REFERENCE_DIGEST` (the macOS artifact)
/// with the Linux digest it was supposed to compare against, making
/// the comparison vacuous or racy. The pin: each host half is
/// cfg-gated to the host that owns it (macOS reference vs Linux
/// comparison), and every `hm102_pins` invocation on the Linux job
/// carries a name filter after `--ignored` so no run can pick up the
/// other host's half.
#[test]
fn hm102_a1_the_t4_comparison_pins_never_cross_run_or_clobber_the_reference() {
    let pins = std::fs::read_to_string(repo_root().join("crates/hbr-cli/tests/hm102_pins.rs"))
        .expect("the hm102 pin file exists");
    let macos_attributes = attributes_before(&pins, "fn a1_t4_the_macos_reference_digest(");
    assert!(
        macos_attributes.contains(&"#[cfg(target_os = \"macos\")]"),
        "a1_t4_the_macos_reference_digest is compiled only on a macOS host — \
         a Linux run must never overwrite the reference artifact; attributes: \
         {macos_attributes:?}"
    );
    let linux_attributes = attributes_before(
        &pins,
        "fn a1_t4_the_linux_digest_equals_the_macos_reference(",
    );
    assert!(
        linux_attributes.contains(&"#[cfg(target_os = \"linux\")]"),
        "a1_t4_the_linux_digest_equals_the_macos_reference is compiled only on \
         a Linux host; attributes: {linux_attributes:?}"
    );

    let workflow = workflow("linux-ship-t4.yml");
    let step = step_after(&workflow, "The T4 tier");
    let mut ship_invocations = 0;
    for line in step.lines().map(str::trim) {
        if !line.starts_with("cargo test") || !line.contains("--test hm102_pins") {
            continue;
        }
        ship_invocations += 1;
        let after = line
            .split_once(" -- ")
            .map(|(_, tail)| tail)
            .expect("the invocation passes test-harness args after --");
        let tokens: Vec<&str> = after.split_whitespace().collect();
        assert!(
            tokens.contains(&"--ignored"),
            "the T4 invocation runs its ignored pins: {line}"
        );
        assert!(
            tokens
                .iter()
                .skip_while(|token| **token != "--ignored")
                .skip(1)
                .any(|token| !token.starts_with('-')),
            "the hm102_pins invocation carries a name filter after \
             --ignored so it cannot pick up the other host's half: {line}"
        );
    }
    assert_eq!(
        ship_invocations, 2,
        "the Linux step runs the a2 pin and the a1 comparison as separate \
         filtered invocations: {step}"
    );
    assert!(
        step.contains("--ignored a2_t4_the_real_toolchain_ships_the_fixture_app"),
        "the a2 pin keeps its own filtered invocation: {step}"
    );
    assert!(
        step.contains("--ignored a1_t4_the_linux_digest_equals_the_macos_reference"),
        "the a1 comparison keeps its own filtered invocation: {step}"
    );
}
