# STATUS.md — hobereau handoff (session of 2026-12-20, one-hundred-fifth session)

## Session one hundred five (2026-12-20) — current handoff

> Session one hundred five summary: **HM-125 (`api_stability`, `partial` →
> `done`) — slice c landed: the public-API snapshot machinery over the
> real tools (`xtask/src/api.rs`: `PUBLISHED_CRATES` = hbr-cli +
> hbr-plugin-sdk, `check_snapshots`/`verify_snapshots_fresh`/
> `latest_release_tag`/`verify_semver` through the `hbr-exec` runner
> seam), the real `cargo public-api` 0.53.0 snapshots checked in
> (`docs/api-snapshots/hbr-cli.txt` 4034 items, `hbr-plugin-sdk.txt` 344
> items), the G8 gate wired (`cargo xtask api-gate`, gates G0–G8, the CI
> `api-gate` job installing cargo-public-api + cargo-semver-checks +
> nightly), pins 6/6 (`xtask/tests/hm125_pins.rs`, A1 quoted verbatim),
> and the semver evidence: `cargo xtask api-gate` exit 0 ("freshness:
> fresh; semver: no previous release tag — the checked-in snapshot is
> the v0.9 baseline (first freeze)"), `cargo semver-checks
> --baseline-rev 5cc7357` exit 0 for both published crates (hbr-cli 0
> breaking changes; hbr-plugin-sdk 208 checks pass). Session fallout
> fixed: the workspace did not compile at HEAD (hbr-mcp `session.rs`
> + the xtask hm122 pin harness constructed `Pipeline` without the
> slice-a `unstable_features` field) and the `HBR-0934` registry row was
> missing for the shipped constant — both repaired. The fourteen
> hardware-gated partials stay blocked-external; HM-126 (GA) is next and
> now unblocked.**
> The full evidence lives in the milestone Progress logs.

## Gate state (verified this session)

`cargo fmt --all --check` clean (it caught a pre-existing unformatted
`copy_tree` block in `crates/hbr-cli/tests/hm125_pins.rs` — fixed);
G1 clippy `--workspace --all-targets --all-features -D warnings -W
clippy::pedantic` exit 0 (six pedantic errors in the new code fixed en
route: doc-lazy-continuation, double-must-use, needless-pass-by-value,
doc-markdown, map-unwrap-or, similar-names); G2 `cargo test --workspace
--all-features`: the fresh full pass ran **2258 passed / 2 failed**, both failures the
stale generated pages (`docs/site/src/reference/cli.md`) that session
104's unstable-tier CLI growth left behind — the pages are regenerated
this session (`docs-site generate` over cli.md/diagnostics.md/versions.md)
and the failing suite re-ran **7 passed / 0 failed**; G3 `cargo test
--workspace --benches` exit 0 (**741 passed / 0 failed**); G6 `RUSTDOCFLAGS="-D
warnings" cargo doc --workspace --no-deps` exit 0 after five pre-existing
broken intra-doc links were repaired (hbr-cli project.rs ->
`hbr_model::ModelError::ScaleTargetUnknown`, hbr-daemon chaos.rs
crate::watch paths, xtask mutants.rs RepoFile, scoreboard.rs gaps.toml,
hbr-model manifest.rs private UnstableTable); the real G8 re-run after
`cargo clean` exited 0 (freshness: fresh — the committed snapshots are
byte-reproducible from the real tool) (build env: rustup/rustc 1.99.1;
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`; the sandbox disk
(~10 GB, pruned per gotcha (5)) forced `-j 1` on the G2/G3/G6 batches to
keep the link-peak inside the budget); allow/expect grep over crates/
xtask/ src/tests/examples = 0; `cargo xtask docs-check` 129/129;
`cargo xtask codegen` 558 constants (the +1 is `HBR-0934`). The real
G8 gate + the semver runs are the session's evidence (exit 0, above).
NOT-RUN: G4 `cargo deny check licenses bans` and the networked cargo-vet
job (network installs could not fit beside the two API toolchains on the
sandbox disk); the MSRV G7 `cargo +1.90 check` pass (the 1.90 toolchain
install did not fit; CI runs it on every PR); macOS-corpus tiers
(CI-owned per A.12). No `ci-bundle` feature exists in this workspace
(only `ship-t4`, which needs a Linux swift.org toolchain +
`HBR_SDK_ROOT`); the conflict-features check is `--all-features`, which
G1/G2 run.

Gotchas for the next session: (1) the G8 snapshots are pinned to the
rustdoc-JSON rendering of the pinned nightly — a toolchain bump
re-renders them; recover with `cargo xtask api-snapshot` + review (the
policy doc documents this); (2) `cargo semver-checks` needs full git
history for a baseline tag — the CI `api-gate` job checks out with
`fetch-depth: 0`; (3) the first `v*` release tag flips the gate's
semver half from "baseline recorded" to a real current-vs-release diff —
no gate change needed; (4) registry/src and registry/cache under
CARGO_HOME can be deleted between gate batches to reclaim ~700 MB (the
sources re-extract on demand); (5) disk: prune
`target/debug/deps` test binaries between gate runs, and prefer `-j 1`
for the workspace-wide link steps on this sandbox; (6) the unstable
registry is append-only (`crates/hbr-cli/src/unstable.rs` `FEATURES`).

## Explicitly left undone (next milestones)

- **HM-126 (v1.0.0 GA) is next and eligible** (size M; depends_on
  HM-125/123/121/120/122/119/117/102/103 — all done in code). Read
  `milestones/HM-126.md` fully; slice a is the machine-checked GA
  checklist (`cargo xtask ga-check`, A1) + the known-gaps generator from
  the unsupported-feature registry (A3, the registry lives in
  `crates/hbr-cli/src/ship.rs`); slice b/c is A2 (reproducible release
  artifacts + install/upgrade tests from the last two minors — no minor
  releases exist yet, so that half records its blocked state honestly).
- The fourteen hardware-gated partials (HM-39/40/42/55/61/62/80/82/85/
  86/101/102/106/110) stay blocked-external.
- HM-125's rustdoc-policy application ("non_exhaustive as each crate
  publishes") rides the future publish milestones; recorded in
  `docs/api-stability.md`.

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Read `status.md` top block, then
`milestones/HM-126.md` fully, then `xtask/src/security.rs` (the
security-check shape is the model for `ga-check`: repository checks
through the runner seam, typed refusals, the pins test file).
2. First micro-step (TDD red): `xtask/tests/hm126_pins.rs` quoting the
HM-126 pins verbatim; A1 fails before any code lands.
3. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
clippy::pedantic`), `cargo test --workspace --all-features`,
`cargo test --workspace --benches`, the allow/expect grep, the `-D
warnings` doc build, `cargo +1.90 check --workspace --all-targets`,
`cargo deny check licenses bans`, `cargo xtask docs-check`,
`cargo xtask api-gate` (the new G8), run every touched example once.
Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
this file. Zip = full tracked tree + explicit untracked enumeration
(never `git ls-files --others --exclude-standard` alone).

---
