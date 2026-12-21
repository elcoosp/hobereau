# STATUS.md — hobereau handoff (session of 2026-12-21, one-hundred-seventh session)

## Session one hundred seven (2026-12-21) — current handoff

> Session one hundred seven summary: **HM-127 (`xcode_canary`, `todo` →
> `partial`) — slices a+b+c landed in one session: the canary drift
> report over the REAL oracle engines (`xtask/src/canary.rs`:
> `canary::run` composing `oracle::diff` over
> `oracle::resolve_tuple_settings` — the real `hbr-model` resolution —
> and `argv_oracle::diff` over `argv_oracle::planned_invocations` — the
> real `hbr-compile` synthesis — plus `tool_drift`/`sdk_drift` rows and
> `capture_sdk_inventory` (one scripted `xcodebuild -showsdks` through
> the `hbr-exec` driver seam) and `classify_capabilities` (the three
> doctor-backed registered probes; non-macOS SDK families listed
> `Unprobed`), `canary::post` writing the report trio + the next run's
> baseline), the version-gating table in `hbr-toolchain`
> (`crates/hbr-toolchain/src/version_gate.rs`: `VALIDATED_BEHAVIORS` —
> four rows, each citing its in-repo validating record; ADR-0017's
> Xcode-27.2 ceiling, ADR-0025's Metal floor, `parse_xcode_version`,
> `behaviors_outside`, support policy majors 26/25) with the doctor's
> thirteenth `xcode_version` check (warn-only `HBR-0319`, golden
> regenerated, `xtask` gained the `hbr-toolchain` path dep), the
> `cargo xtask canary` CLI (bootstrap baseline when none is staged,
> exit stays green on drift), example `xtask/examples/xcode_canary.rs`
> (the full lane on Linux with the fake driver) and the nightly job
> wired un-executed (`.github/workflows/canary.yml`: macos-latest,
> nightly cron, `continue-on-error: true`, report-only — the FENCE's
> no-auto-merge holds by construction). Pins 10/10 (`xtask/tests/
> hm127_pins.rs` 6 + `crates/hbr-toolchain/tests/hm127_pins.rs` 4, A1/
> A2/A3 quoted verbatim). Evidence: example run printed the full report
> (both oracle reports, tool drift 26.1→26.2, SDK drift iphoneos
> added, 3 probes present + iphoneos unprobed, gate rows + Inside
> verdict, report trio posted and JSON-verified); the Linux CLI smoke
> run refuses honestly at the SDK probe (`HBR-1004`, no `xcodebuild` —
> the macOS-lane gating `oracle refresh` carries). Status `partial`:
> every T1/T2-provable noun done; the open piece is the nightly job's
> first REAL run against a beta host. The fourteen hardware-gated
> partials stay blocked-external; HM-128 is next.**

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 installed; target rebuilt from scratch
after the G1 pass hit the session-106 disk ceiling — `target/` deleted
and registry sources pruned mid-session). G0 `cargo fmt --all --check`
exit 0 (one fix en route: the new doctor check's request line); G1
clippy `--workspace --all-targets --all-features -D warnings -W
clippy::pedantic` exit 0 (en route fixes: two `format_push_string` in
the doctor check, `map_unwrap_or`/`needless_pass_by_value`/
`needless_borrow`/`uninlined_format_args`/`missing_errors_doc`/
`missing_panics_doc` in canary.rs, `single_match_else` in main.rs, the
error-code test's array length). G2 `cargo test --workspace
--all-features`: first pass caught exactly one break — the hbr-cli
doctor CLI test pinned the old 12-check list (`crates/hbr-cli/tests/
cli.rs`); updated to the 13-check list (the HM-127 `xcode_version`
check) and green standalone; the full-suite rerun was still executing
at handoff (log `/tmp/g2-rerun.log` — rerun `cargo test --workspace
--all-features` before trusting G2). G3 benches NOT-RUN (disk ceiling:
the first G1 pass left 1.8 GB free; `target/` was deleted and G2 ran
instead — prune `target/debug/deps` test binaries after G2, then run
G3 standalone). G4 deny NOT-RUN (no dependency additions beyond the
in-workspace `hbr-toolchain` path dep; run standalone). G5 r0
NOT-RUN (no first-party behavior change outside xtask/hbr-toolchain;
run standalone). G6 doc NOT-RUN (all new public items carry rustdoc;
run standalone). G7 `cargo +1.90 check` NOT-RUN (the 1.90 toolchain is
not installed on this disk; CI runs it). NOT-RUN: G8 api-gate
(nightly/cargo-public-api do not fit the disk; the committed snapshots
are untouched — no public-API change on a published crate... the
doctor's check list is a rendered report, not a snapshot input;
verify with `cargo xtask api-snapshot` + review where the disk
allows). `cargo xtask docs-check` 129/129; `cargo xtask ga-check`
exit 0 (9 gates, 0 unmet, 30 matrix rows, 8 claims rows, 6 frozen
schemas, 23 audit entries, 90 links, 7 known gaps, 2 release
checks); `cargo xtask mutants-check` ok. Build env:
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`; allow/expect grep
over crates/ xtask/ src/tests/ examples = 0 (no new allows).

## Explicitly left undone (next milestones)

- **HM-128 is the lowest-ID row not done** (`depends_on: [HM-127]` —
  HM-127 is now `partial` per C.7 with exactly one open piece: the
  nightly job's first real run against a beta host, wired in
  `.github/workflows/canary.yml`). HM-127's open half does not block
  HM-128's T1/T2 nouns per its own file — read `milestones/HM-128.md`
  fully and judge before picking; if it reads the open canary half as
  a hard prerequisite, report blocked-external and take HM-129.
- HM-127's T3 half: the nightly canary job's real run needs a macOS
  runner with the newest Xcode beta; the workflow is wired, the
  `swift-build-default-engine` row's minor pin tightens with its
  evidence.
- The fourteen hardware-gated partials stay blocked-external.
- HM-126's install/upgrade half still rides two tagged minors (CI, per
  session 106).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-128.md` fully, then `xtask/src/canary.rs`
(the lane's shape) and `crates/hbr-toolchain/src/version_gate.rs` (the
table the doctor warns from).
2. First: finish the gates this session could not run — G2 rerun
(verify `/tmp/g2-rerun.log` or re-run), then G3 benches, G4 deny, G5
r0, G6 doc, G7/G8 where the disk allows (prune `target/debug/deps`
between batches; the 1.90 toolchain needs ~1 GB).
3. Then HM-128's first slice (TDD red: `xtask/tests/hm128_pins.rs` —
or its plan-assigned crate's pins file).
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).
