# status.md — hobereau handoff (session of 2026-12-06)

## What was completed this session

Two milestones, both green end-to-end (G0-G6 + allow-grep; see "Gate state"):

- **HM-07 — hbr-exec: ToolDriver, RealDriver, process groups, env policy.**
  New production crate `crates/hbr-exec` (branch `feat/hbr-exec-tool-driver-seam`):
  `ToolRequest{argv,env,cwd,stdin,timeout,limits,tag}`, `ToolResponse{exit,signal,
  stdout,stderr,dur,stdout_spill,stderr_spill}`, sync `ToolDriver` trait,
  `RealDriver` (process_group(0) spawn, whole-group timeout kill via
  `rustix::process::kill_process_group`, output caps with full-stream spill
  files, exact-env application), `EnvPolicy` (moved from legacy
  `hbr-toolchain::ToolEnv`), `RecordingDriver` (deterministic NDJSON),
  `TokenSource` jobserver hook (HM-13 integration point), `ExecError` mapped to
  registry codes HBR-1006..1011. Acceptance pins A1-A4 are quoted verbatim in
  `crates/hbr-exec/tests/{pins.rs,repo_spawn_seam.rs}`.
- **HM-08 — hbr-fixtures v2.** `FakeDriver` re-pointed onto the hbr-exec seam
  (the v1 trait/ToolRequest/ToolResponse were deleted from fixtures), binary
  plist writer (`PlistValue::to_binary`, bplist00 subset), `FixtureTree`
  two-roots builder, `info_plist`/`xcodeproj_tree`/`swiftpm_package_tree`
  builders, proptest strategies (`strategy_token`/`strategy_settings`/
  `strategy_argv`), pins A1-A4 in `crates/hbr-fixtures/tests/pins_v2.rs` +
  `tests/strategies.rs`. Consumers `hbr-bundle`/`hbr-sign`/`hbr-compile`/
  `hbr-toolchain` now keep hbr-fixtures as a dev-dependency only.

## Architectural decisions made

- ADR-0001 executed: the v1 `hbr-fixtures::ToolDriver` seam is torn down and
  re-pointed at `hbr-exec`; `hbr-toolchain` no longer depends on test support
  (audit finding F11 fixed). `hbr-toolchain` re-exports
  `hbr_exec::{EnvPolicy, ToolDriver, ToolRequest, ToolResponse}` for its
  probe/doctor signatures.
- Registry: the provisional 10xx xtask block (HM-03 drift) was resolved —
  xtask shrank to its five used codes (HBR-1001..1005, nothing renumbered),
  hbr-exec owns HBR-1006..1099. `cargo xtask codegen` now emits rustfmt-clean
  wrapping so the G0 fmt gate and the HM-06 drift test agree.
- Workspace lints: `clippy::result_large_err` is allowed once in
  `[lints.clippy]` with rationale (the by-value `Diagnostic` error contract is
  workspace-wide; boxing it is a docs-milestone decision). All other pedantic
  lints are fixed in code, no per-item suppressions.

## Gate state (verified in this session)

`cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; `cargo test
--workspace --all-features` 80 suites ok; `cargo test --workspace --benches`
19 suites ok; `RUSTDOCFLAGS=-D warnings cargo doc --workspace --no-deps` PASS;
allow/expect/cfg_attr(allow) grep over crates/+xtask = 0 hits.
**IMPORTANT drift found and fixed:** at session start (HEAD e6886e0) gates G0
and G1 were RED despite milestone logs claiming green (long-line constants in
`codes.rs` broke fmt; dozens of pedantic lints in hbr-fs/hbr-diag/tests). The
HM-05/HM-06 progress logs' "gates green" claims do not match the code they
shipped — recorded as drift in `.github/pr-body.md`.

## Explicitly left undone (next milestones)

- **hbr-link** and **hbr-cli** still hold hbr-fixtures as a *production*
  dependency (the v1 `Linker::probe(&FixtureSet)` signature and the CLI demo
  pipeline). Per ADR-0001 only the toolchain edge was this session's tracked
  defect; the link/cli edges belong to their own v2 milestones (HM-26+/HM-30).
- HM-09 (hbr-cas TLV ActionKey) still carries the v1 canonical-JSON preimage
  (`crates/hbr-cas/src/key.rs`) — needs-refactor, untouched.
- Legacy crates (hbr-graph, hbr-model, hbr-swiftpm, hbr-compile, hbr-link,
  hbr-bundle, hbr-sign, hbr-cli, hbr-cas, hbr-toolchain) implement the v1
  architecture and are rewritten milestone by milestone (HM-11+ onward).
- cargo-deny (G4) was not run locally (cargo-deny not installed in this
  sandbox); rustix + proptest were added with license-compatible terms
  (Apache-2.0/MIT) but the G4 gate must confirm.

## Where the next agent should start

1. Read `ROADMAP.md` Part C and `milestones/HM-09.md` (lowest-ID todo after
   HM-07/HM-08; HM-04+HM-06 dependencies are done in code).
2. Read the reconciliation/verdict table and drift section in
   `.github/pr-body.md` of this session — it explains the v1-vs-v2 crate
   situation.
3. Run `cargo xtask gates` first to confirm the green baseline.
4. HM-09's first micro-step: a failing test in `crates/hbr-cas` pinning
   HM-09 A1 verbatim ("ActionKey format is hbr:v1:<domain>:<blake3-hex> and
   excludes absolute paths, mtimes, and non-whitelisted env") against a TLV
   preimage, then replace the canonical-JSON preimage in
   `crates/hbr-cas/src/key.rs` (ADR-0002 covers the TLV decision).
5. Keep `hbr-fixtures` dev-dep-only for any crate you touch; if you touch
   hbr-link's probe or hbr-cli's pipeline, plan the fixtures edge removal as
   part of that work and record it in the PR drift section.
