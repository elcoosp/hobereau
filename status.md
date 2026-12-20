# STATUS.md — hobereau handoff (session of 2026-12-20, one-hundred-sixth session)

## Session one hundred six (2026-12-20) — current handoff

> Session one hundred six summary: **HM-126 (`ga_release`, `todo` →
> `done`) — slices a+b landed: the machine-checked GA checklist over the
> real gate runner (`docs/ga.toml` `hbr-ga-checklist-v1`: nine
> `[[gate]]` rows mirroring `xtask::gates::gates`, the `[compat]`
> matrix section, the `[release]` workflow section) and
> `cargo xtask ga-check` (`xtask/src/ga.rs`: `load_checklist`/`check` —
> the A1 parity/spelling/verification-record refusal over the real gate
> list, the compat/claims/schemas/audit/links live checks re-run
> through `docs_check`/`security`/`docs_site`, the A2 release-workflow
> contract; the `Ga` variant mapped in `xtask/src/error.rs` to the
> no-new-code `HBR-1004` infra precedent), the A3 known-gaps generator
> (`cargo xtask ga-gaps` renders `hbr_import::registry::REGISTRY` — 7
> entries — into the checked-in `docs/known-gaps.md`, byte-compared
> fresh in `check_known_gaps`, `validate_gap` refusing a non-rendering
> code label or an empty workaround), and the A2 upgrade harness
> (`upgrade_plan` through the real `git tag --list v*` seam +
> `install_and_upgrade` driving the real `install.sh` and
> `hobereau --version` probes through the `hbr-exec` runner seam) — the
> tree has no prior minor tags, so `ga-check` records the honest
> `UpgradeState::Blocked` and CI runs the half once two minors tag.
> Pins 8/8 (`xtask/tests/hm126_pins.rs`, A1/A2/A3 quoted verbatim),
> example `xtask/examples/ga_release.rs` (the full ga-check + the
> scripted upgrade demo with each seam call printed). Evidence: `cargo
> xtask ga-check` exit 0 (9 gates listed, 0 unmet, 30 matrix rows, 8
> claims rows, 6 frozen schemas, 23 audit entries, 89 links, 7 known
> gaps, 2 release checks), docs-check 129/129. The fourteen
> hardware-gated partials stay blocked-external; HM-127 is next.**
> The full evidence lives in the milestone Progress logs.

## Gate state (verified this session)

Fresh sandbox this session (rustup/rustc 1.99.1 installed, `--depth 50`
clone unshallowed after G2's provenance pin caught the truncated
history). G0 `cargo fmt --all --check` exit 0 via the gates runner
(the first run caught the new ga files unformatted — `cargo fmt --all`
fixed, re-run green); G1 clippy `--workspace --all-targets
--all-features -D warnings -W clippy::pedantic` exit 0 via the runner
(three pedantic errors in the new code fixed en route: inline-format,
useless-vec, the error-cases array count); G2 `cargo test --workspace
--all-features` exit 0 via the runner (run 5; the run-2/4 failures were
the shallow-clone provenance pin in `xtask/tests/corpus.rs` — fixed by
unshallowing — and the stale generated `docs/site/src/versions.md`
page: HM-126's flip marks the v1.0 train released, so the generator
lists it; regenerated with `docs-site generate` and the suite passed);
G3 `cargo test --workspace --benches` exit 0 (43 suites ok / 0 failed;
run-5's G3 died on disk exhaustion at the bench link peak — pruned
per gotcha (5), standalone re-run green); G4 `cargo deny check licenses
bans` exit 0 (bans ok, licenses ok); G5 `cargo test --workspace
--all-features r0` exit 0 (286 result lines ok / 0 failed); G6
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` exit 0.
NOT-RUN: G7 `cargo +1.90 check --workspace --all-targets` (the 1.90
toolchain was installed and then reclaimed under disk pressure — the
full check does not fit beside the test artifacts on this ~10 GB disk;
CI runs it on every PR; recorded `ci` in `docs/ga.toml`); G8 `cargo
xtask api-gate` (nightly + cargo-public-api + cargo-semver-checks do
not fit the disk; the committed snapshots are untouched this session —
no public-API change on a published crate — and the CI `api-gate` job
runs it on every PR); macOS-corpus tiers (CI-owned per A.12). One flake
observed once and not reproduced: the HM-122 allocation-ratio pin
(`hbr-graph/tests/hm122_pins.rs`, 1.86x < 2x under parallel test
threads) passed standalone and in the next full pass. Build env:
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=1`
(two-core sandbox); allow/expect grep over crates/ xtask/ src/tests/
examples = 0; `cargo xtask docs-check` 129/129; `cargo xtask ga-check`
exit 0 after the G4 record upgrade (links 90 — the regenerated
versions page adds the v1.0 reference-set link). No `ci-bundle`
feature exists in this workspace (only `ship-t4`, which needs a Linux
swift.org toolchain + `HBR_SDK_ROOT`); the conflict-features check is
`--all-features`, which G1/G2 run.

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
registry is append-only (`crates/hbr-cli/src/unstable.rs` `FEATURES`);
(7) a `--depth` clone breaks `xtask/tests/corpus.rs`'s provenance pin
(the manifest pins the sample's last-touching commit; unshallow before
the gates); (8) flipping a milestone whose `release:` train has no
released-marking milestone yet stales `docs/site/src/versions.md` —
regenerate with `cargo xtask docs-site generate` and let the versions
test confirm.

## Explicitly left undone (next milestones)

- **HM-127 is the lowest-ID row not done** (its `depends_on` are
  HM-126 done this session + HM-39/HM-40 — the hardware-gated
  partials: T2 halves done in code, T3 halves CI-wired). Read
  `milestones/HM-127.md` fully and judge its nouns' gating before
  picking; if its remaining nouns are all hardware-gated, report it
  blocked-external and take the next row. Session-106 disk note: the
  sandbox hit ENOSPC at the G3 bench link peak and the test binaries
  were pruned to fit — the first HM-127 slice needs the session-106
  prune-between-batches playbook (bench/doc artifacts deleted, the
  workspace-wide gates re-run in batches) budgeted at ~2.5 h of `-j 1`
  compile time on the two-core sandbox; slice a's own code is T1/T2
  and writes fine on Linux.
- The fourteen hardware-gated partials (HM-39/40/42/55/61/62/80/82/85/
  86/101/102/106/110) stay blocked-external.
- HM-126's remaining half: the real install/upgrade run from the last
  two minors needs two tagged prior minors — CI runs the harness once
  the second minor tags (recorded honestly by `ga-check` as
  `UpgradeState::Blocked`).
- HM-125's rustdoc-policy application ("non_exhaustive as each crate
  publishes") rides the future publish milestones; recorded in
  `docs/api-stability.md`.

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=1`. Unshallow the clone if
it is shallow (`git fetch --unshallow`). Read `status.md` top block,
then `milestones/HM-127.md` fully, then `xtask/src/ga.rs` (the
ga-check shape: checklist parity over a real list, live checks through
the landing modules, typed refusals, the pins test file).
2. First micro-step (TDD red): `xtask/tests/hm127_pins.rs` quoting the
HM-127 pins verbatim.
3. Gates before handoff: `cargo xtask gates` (G0-G8; on this disk,
prune `target/debug/deps` test binaries between the G2 and G3 batches
and run the tail gates standalone as session 106 did), the allow/
expect grep, `cargo xtask docs-check`, `cargo xtask ga-check`, run
every touched example once.
Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
this file. Zip = full tracked tree + explicit untracked enumeration
(never `git ls-files --others --exclude-standard` alone).

---
