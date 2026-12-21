# The annual platform-adoption playbook (HM-128)

Apple ships a new major Xcode (and its SDKs) roughly every year at WWDC.
This playbook is the repeatable sprint that follows each release: the
platform tables, the preflight rule dates, the recorded oracle captures
and the tool-version expectations all move, and hobereau has to adopt
the new SDK honestly — captured, validated and gated — never
speculatively. Copy this file as the next cycle's milestone each year
(the ROADMAP section C.8 contract: the plan changes through a docs
milestone, never a silent edit).

The harness behind this playbook is `cargo xtask wwdc-cycle`
(`xtask/src/wwdc.rs`): it reads the inventory below, stamps each listed
file with the Xcode version its content was last validated against, and
fails when a listed file is stale relative to the SDK version in use
(HM-128 A2). Executing the sprint produces one PR updating every listed
file, with the corpus manifest green (HM-128 A1).

## When to run

The first working session after the next major Xcode release following
GA — never earlier (the FENCE below: no speculative support for
unreleased SDKs). The nightly canary (`.github/workflows/canary.yml`,
HM-127) is the tripwire: its first drift report against the new beta
opens the cycle.

## The sprint

1. **Capture on the beta host** (macOS with the new Xcode installed):
   run the nightly canary lane by hand —
   `cargo xtask canary --out build/canary-<version>` — and read the
   posted drift report (`canary-report.md`). Report only, human triage:
   the report names the moved stamps, the SDK-structure changes and the
   unprobed capabilities. Do not auto-merge any fix (the FENCE).
2. **Refresh the oracle captures**: `cargo xtask oracle refresh` and
   `cargo xtask argv-oracle refresh` against the new Xcode, then update
   the shrink-only ratchets (`build/oracle/ratchet.toml`,
   `build/argv-oracle/ratchet.toml`) exactly as the refresh commands
   print. A capture that cannot be recorded on the beta host is a
   finding, not a gap to paper over — record it in the cycle's PR
   description.
3. **Update the inventoried files** (the list below): every file carries
   an `sdk-stamp: M.m` marker; raise each stamp to the new
   `(major, minor)` only after the file's content was validated against
   that Xcode on the beta host.
4. **Prove the corpus green**: `cargo xtask corpus validate` (the
   manifest schema, the pinned SHAs, the licenses — the T2 half every
   session can run) and, on the macOS nightly, the full R0 corpus run
   (HM-33 A1: the corpus never runs on session gates).
5. **Ship one PR** carrying every inventoried file's update, the
   refreshed captures and the ratchet moves. One PR per cycle — the
   annual adoption is one reviewable decision, not a drip.

## The data-file inventory

The `cycle-files` block below is machine-readable: `cargo xtask
wwdc-cycle` parses exactly this block, reads each listed file's
`sdk-stamp: M.m` marker and compares it against the SDK version in use
(probed through the real `hbr-exec` driver seam — `xcodebuild
-version`). A listed file that is missing, unstamped or stamped lower
than the SDK in use fails the check (HM-128 A2; the test lives in
`xtask/tests/hm128_pins.rs`).

```cycle-files
crates/hbr-dist/src/preflight_rules.toml | preflight rule dates: the App Store floors and the effective_from dates Apple policy moves each cycle
docs/XCODEBUILD-COMPAT.md | the xcodebuild compatibility surface: the flag, action and tool-output tables the shim replays
corpus/manifest.toml | the pinned corpus tool-version expectations the nightly builds each entry against
crates/hbr-toolchain/src/version_gate.rs | the validated-behavior window and the support-policy majors (code-held data, HM-127 A3)
```

(One row per line: the repo-relative path, then `|`, then what changes
per cycle. Blank lines inside the block are ignored.)

## The stamp convention

Each inventoried file carries one `sdk-stamp: M.m` marker in its native
comment syntax — `#` for TOML, `//` for Rust, `<!-- -->` for Markdown.
The stamp means: *this file's content was last validated against Xcode
M.m on the beta host*. It is a version, never a date, and it rides the
file it stamps (ROADMAP section C.3: nothing keyed or cached carries
wall-clock). A file listed here without a stamp fails the check — the
harness refuses to trust a file whose validation provenance is missing.

## FENCE (what this playbook must not do)

- No speculative support for unreleased SDKs: every stamp move cites a
  real beta-host validation from this cycle's canary/oracle evidence.
- No auto-merge of drift fixes (HM-127's FENCE carries over): the
  cycle's PR is reviewed like any other.
- No new data file silently left out of the inventory: a file that
  starts changing per cycle is added to the `cycle-files` block in the
  same PR that first moves it.
