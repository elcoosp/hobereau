# STATUS.md — hobereau handoff (session of 2026-12-21, one-hundred-eighth session)

## Session one hundred eight (2026-12-21) — current handoff

> Session one hundred eight summary: **HM-128 (`wwdc_cycle`, `todo` →
> `done`) — slices a+b+c landed in one session: the playbook
> (`docs/playbooks/annual-cycle.md`: the five-step sprint — canary on
> the beta host, oracle refreshes, inventoried-file updates, corpus
> validate + the macOS R0 run, one PR — the machine-readable
> ```cycle-files inventory, the `sdk-stamp: M.m` convention and the
> no-unreleased-SDKs FENCE) and its harness in `xtask`
> (`xtask/src/wwdc.rs`: `wwdc::run` parses the playbook's inventory,
> probes the SDK in use through the REAL `hbr-exec` driver seam — one
> `xcodebuild -version`, parsed by the real
> `hbr_toolchain::version_gate::parse_xcode_version` the canary stamps
> use — reads every listed file's stamp and validates the REAL corpus
> manifest via `corpus::load_manifest` + `validate_entries`;
> `wwdc::check` fails stale/unstamped/corpus legs naming the offending
> paths; `CyclePlan::render_report_table` names the one PR;
> `to_json_value` stamps `hbr-wwdc-cycle-report-v1`), the four real
> per-cycle data files stamped `sdk-stamp: 26.2` this session
> (`crates/hbr-dist/src/preflight_rules.toml` — the file the plan
> itself names "Apple policy changes land here in the annual cycle
> (HM-128)" — plus `docs/XCODEBUILD-COMPAT.md`,
> `corpus/manifest.toml` and `crates/hbr-toolchain/src/version_gate.rs`
> as code-held data), the `cargo xtask wwdc-cycle` CLI (posts
> `build/wwdc-cycle-report.json`, gate exit on staleness — unlike the
> report-only canary, the cycle is a gate) and the example
> `xtask/examples/wwdc_cycle.rs` (both verdicts on Linux with the fake
> driver). Pins 2/2 (9 tests, `xtask/tests/hm128_pins.rs`, A1/A2
> quoted verbatim; A1 is the full execution e2e on a self-contained
> fixture — the run names the one PR with the corpus manifest green,
> the stamps raise, the cycle goes green; A2's two halves run over the
> REAL repo playbook + files). Evidence: the example run printed the
> adopted-state green report and the cycle-due report naming the one
> PR (4 files); the Linux CLI smoke run refuses honestly at the
> version probe (`HBR-1004` `sdk-in-use`, no `xcodebuild`). The typed
> `XtaskError::Wwdc` maps to the registered `HBR-1004` per the
> HM-32..HM-127 infra precedent (front matter: diagnostic blocks
> none). Bonus ratchet: the first full-workspace G2 pass caught
> session 107's unfinished rerun — the committed generated page
> `docs/site/src/reference/diagnostics.md` was stale (HBR-0319
> missing); regenerated via `cargo xtask docs-site generate` and
> green. Status `done`: tiers T1/T2 are fully in-session provable;
> the yearly execution repeats the playbook per cycle by design.**
>
> Bonus row (budget remained): **HM-129 (`build_farm`, `todo` →
> `partial`) — slice a landed: the worker agent (`crates/hbr-remote/src/
> worker.rs`: `WorkerAgent::probe` enrolls through the REAL
> `hbr-toolchain` probe + fingerprint seams, `advertises` emits the
> exact HM-99 A2 wire constants sorted by name, `accept` refuses any
> action whose required fingerprint properties disagree — typed
> `HBR-1916`, the worker-side mirror of `HBR-1915`;
> `from_fingerprints` is the replay path) with the registry's next
> codes appended (`HBR-1916`/`HBR-1917`, codegen 561 constants), the
> typed error variants, pins 1/4 (`crates/hbr-remote/tests/
> hm129_slice_a.rs` 3 tests, A1 verbatim — including the client-worker
> round-trip through the REAL `RemoteRunner::action_spec` lowering over
> the mock REAPI transport) and the example
> `crates/hbr-remote/examples/build_farm.rs` (all three verdicts
> printed). Open: slices b (A2 sandbox + leak test), c (A3 autoscaler
> goldens), d (A4 image recipes, T4 hardware-gated).**

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 installed; `ship` 0.2.1 installed from
`elcoosp/ship --locked`). G0 `cargo fmt --all --check` exit 0 (one fix
en route: `crates/hbr-toolchain/tests/hm127_pins.rs` was committed at
107 not-rustfmt-clean — cosmetic reformat only). G1 clippy
`--workspace --all-targets --all-features -D warnings -W
clippy::pedantic` exit 0 (one fix en route: a doc-markdown fence in
`wwdc.rs`). G2 `cargo test --workspace --all-features` exit 0 — 325
`test result: ok` lines, zero FAILED; the first pass failed exactly
the two docs-site staleness tests (the committed diagnostics page
lacked HBR-0319 — session 107's rerun died at handoff), fixed by
regeneration and green on rerun. G3 `cargo test --workspace --benches`
exit 0 (43 `test result: ok` lines). G4 deny NOT-RUN (`cargo-deny` is
not installed in this sandbox; no dependency additions this session —
run standalone where the tool exists). G5 `cargo test --workspace
--all-features r0` exit 0 (289 ok lines). G6 `RUSTDOCFLAGS="-D
warnings" cargo doc --workspace --no-deps` exit 0, zero warnings. G7
`cargo +1.90 check` NOT-RUN (the 1.90 toolchain is not installed and
the disk ceiling left ~500 MB free; CI runs it). G8 api-gate NOT-RUN
(nightly/cargo-public-api do not fit the disk; the committed snapshots
are untouched — `xtask` is not a snapshotted crate and no published
crate's public API changed). `cargo xtask docs-check` 129/129;
`cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix rows, 8
claims rows, 6 frozen schemas, 23 audit entries, 90 links, 7 known
gaps, 2 release checks); `cargo xtask mutants-check` ok. Build env:
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` (the first G2 pass hit
the session-106/107 disk ceiling at 100% — pruned
`target/debug/incremental`, the example binaries and the G2 test
binaries between gates, then re-ran). allow/expect grep over crates/
xtask/ tests/ examples/ benches/ = 0 (no new allows). Conflict features:
none — G1/G2/G3/G5 all ran `--all-features` (the superset of
`ci-bundle`).

## Explicitly left undone (next milestones)

- **HM-129 is the lowest-ID row not done** (`build_farm`, XL,
  `crates: [hbr-remote]`, `depends_on: [HM-126, HM-99]` — both done).
  XL → declare a slice map from its pins and land slices vertically;
  read `milestones/HM-129.md` fully first. Tier T4 pieces may be
  hardware-gated — complete everything T2-provable first (C.7) and
  mark `partial` with the T4 pins open.
- The hardware-gated partials stay blocked-external (fifteen,
  including HM-127's T3 canary run against a beta host — the workflow
  is wired in `.github/workflows/canary.yml`).
- HM-126's install/upgrade half still rides two tagged minors (CI, per
  session 106).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-129.md` fully, then `xtask/src/wwdc.rs` is
only needed if the annual cycle repeats (the playbook and harness are
done — the next cycle starts when Apple ships the next major Xcode).
2. First: re-verify the gates the disk squeezed — G7 (install the
1.90 toolchain where the disk allows) and G4/G8 standalone; G2 is
green as of this session's rerun (log `/tmp/g2-rerun2.log` — rerun
`cargo test --workspace --all-features` before trusting it stale).
3. Then HM-129's first slice (TDD red: its plan-assigned crate's pins
file — `crates/hbr-remote/tests/` per the row's crate list).
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).
