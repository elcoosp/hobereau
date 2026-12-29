# STATUS.md — hobereau handoff (session of 2026-12-24, one-hundred-thirty-seventh session)

# STATUS.md — hobereau handoff (session of 2026-12-24, one-hundred-thirty-eighth session)

## Session one hundred thirty-eight (2026-12-24) — the deleted fold branch's fixes landed on main

> Session one hundred thirty-eight summary: **the session-137 fold was INCOMPLETE —
> the in-flight branch `perf/toolchain-fingerprint-cache` was deleted on the remote
> with its four FIX commits unmerged; only its pins and doc commits had reached
> main, leaving main RED at five rows.** Evidence (all captured this session,
> before any repair): `hbr-toolchain` test `fingerprint` — 5×E0425
> `layout_stamp` missing; `hbr-compile` test `hm25_pins` — 2×E0560
> (`CompileConfig::swift_module_closure`, `SwiftUnit::swift_module_deps` missing);
> `crates/hbr-cli/tests/hm55_pins.rs::a3_intra_project_edges…` — runtime RED
> "the imported module compiles before its importer: 1 < 0";
> `crates/hbr-daemon/tests/hm58_failed_build.rs::a1_a_failed_build_never_records…`
> — runtime RED "a failed build answered the next consult up to date (fingerprint
> c35371…)"; and the HM-29 plist multi-byte whitespace panic was LIVE in
> `crates/hbr-bundle/src/plist.rs::skip_whitespace` (its fix AND its `plist_utf8.rs`
> pin were both branch-only). Every fix was re-derived from the in-tree pins and
> landed: `hbr-toolchain::layout_stamp` + the `fingerprints.v1` memo + the CLI's
> zero-walk warm short-circuit (HM-16); the `-I` dependency-closure search path
> with the two new config fields fed from the merged target graph (HM-25); the
> intra-project ordering edges + the closure link in `link_request` (HM-55); the
> exit-0-only warm-fingerprint record (HM-58); the `len_utf8()` whitespace
> advance + the new `plist_utf8.rs` pin (HM-29).

### Fold status (verified this session)

- macos-corpus **#16**, worker-image-t4 **#4**, xcode-canary **#4** and
  linux-ship-t4 **#9** have NOT fired (the public run pages end at
  #15/#3/#3/#8; the crons are 02:30/04:30/03:45 UTC — the next scheduled
  runs are the first buildable attempts).
- The 16 partial rows' open nouns were re-verified externally gated per row
  (macOS-runner T3 bodies all exist and are lane-wired; HM-101/102 need the
  SDK secret; HM-127 needs sign-in + the artifact; HM-129 needs the
  Apple-silicon image build) — no Linux-writable open pin existed beyond
  the fold repairs, which ARE this session's rows.
- Micro-debt repaired en route: `xtask/tests/hm79_redaction_demo.rs`'s
  unused `mut` (a G1 failure on main, pre-existing from the partial fold).

### Gate state (verified this session)

See `.github/pr-body.md` §d for the commands and results recorded at ship
time. Build env: `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` (2-core,
9.9 GB disk; `target/` pruned once mid-session).

### Where the next session should start

1. Fold the next scheduled nightlies (macos-corpus #16, worker-image #4,
   canary #4, linux-ship #9) from the public run pages; the T3-capture
   rows (HM-39/40/42/55/106) advance on the first green capture step plus
   the human artifact commit.
2. Re-run G4 (deny) / G7 (1.90) / G8 (api-gate) where the tools and disk
   allow.
3. Leave the tree dirty; refresh `ship.toml`, `.github/pr-body.md` and this
   file. Zip = full tracked tree + explicit untracked enumeration.

## Session one hundred thirty-seven (2026-12-24) — the in-flight multi-target PR folded, pinned and cleaned

> Session one hundred thirty-seven summary: **the session inherited an
> UNRECORDED in-flight PR — #130, branch `perf/toolchain-fingerprint-cache`,
> four commits by elcoosp between 15:06 and 17:42 today (after the
> session-135 handoff block): `5b42a6fa` perf(toolchain) stop walking the
> SDK tree per command, `d5038221` the WIP that carries the four build
> fixes, `3971b819` feat(compile) build multi-target SwiftPM packages end
> to end, `d57d9e94` fix(bundle) the plist multi-byte whitespace panic.
> "multi-target" appears NOWHERE in status.md/milestones/docs — the work
> was in flight with red public runs (ci #295/#296, fuzz #50/#51) and 79
> committed `fuzz/target/` build artifacts. This session verified every
> fix at its real seam, added the four missing acceptance pins with full
> red->green captures, repaired the hygiene break (red->green), folded
> the external lane verdicts, and leaves the branch green.**

### The inherit, verified at the seams

- The 24-module bench corpus exposed four gaps between the one-file demos
  and a real multi-target package, in rows the scoreboard called done:
  **HM-25** (a dependent module's `.swiftmodule` was never on the search
  path — the argv now carries `-I <module dir>` for the direct deps and
  the transitive closure), **HM-55** (the plan ordered ONLY cross-project
  edges — intra-project target edges now reach the ordering too; the link
  stage takes the executable's objects plus every transitively dependent
  library's), **HM-58** (the daemon recorded the warm fingerprint BEFORE
  the child ran — a failed build answered "up to date" forever; the
  record now happens only on exit 0), **HM-16** (every command re-walked
  the 36k-file toolchain/SDK trees — the identity stamp content-hashes
  the files an Xcode install rewrites and short-circuits the walk).
- **HM-29**: the plists fuzz target found the real panic on `[0xC2, 0xA0]`
  (the byte cursor split a multi-byte whitespace character).

### The pins (each with a red->green capture)

- `crates/hbr-cli/tests/hm55_pins.rs::a3_intra_project_edges_order_the_plan_and_the_link_takes_the_closure`
  (A3 verbatim; captured RED: "the imported module compiles before its
  importer: 1 < 0" — App declared first compiled first pre-fix).
- `crates/hbr-daemon/tests/hm58_failed_build.rs::a1_a_failed_build_never_records_the_warm_fingerprint`
  (A1 verbatim, through the REAL `hobereaud` binary; captured RED: "a
  failed build answered the next consult up to date (fingerprint
  c35371...)").
- `crates/hbr-compile/tests/hm25_pins.rs::a1_the_compile_argv_search_path_carries_the_dependency_closure`
  (A1 verbatim; captured RED: the pre-fix argv carries no `-I`).
- `crates/hbr-toolchain/tests/fingerprint.rs::a2_the_layout_stamp_is_stable_across_identical_probes`
  + `a2_a_rewritten_identity_file_busts_the_stamp_even_when_its_stat_does_not_move`
  (A2 verbatim; RED at the merge base is the unresolved-API kind —
  `layout_stamp` does not exist there).
- The predecessor's own regression pins verified green: `plist_utf8.rs`
  2/2, `xtask/tests/hm122_pins.rs`'s relink script, `cargo xtask
  fuzz-check` (15 targets, 16 parser crates).

### The hygiene repair (red->green)

`fuzz/target` was NOT covered by the root ignore (`/target` only), so the
predecessor's fuzz run swept 79 build artifacts into a commit. Untracked
all 79 (`git rm -r --cached`), ignored `/fuzz/target`, pinned RED-first by
`xtask/tests/repo_hygiene.rs::the_fuzz_build_output_is_ignored_and_untracked`
(the captured RED: "fuzz/target is gitignored (the root ignore covers
only /target)").

### The fold (public runs, read logged-out)

- ci **#294** (main, `c55799c5`) FAILED — job-level: ONLY `macos`
  ("The job was not acquired by Runner of type hosted even after multiple
  attempts" + the capacity notice, 18m 5s of queue burn); gates/bench/
  deny/msrv/api-gate/docs-site show no failures. ci **#295/#296** (PR
  #130): the same macos-capacity shape, 15m 2s/15m 3s. The ubuntu gates
  are NOT red; main and the branch are capacity-blocked, not broken.
- fuzz **#50/#51** (PR #130) FAILED on the plist crash; **#53** at the
  fixed head `d57d9e94` is GREEN — the fix is runner-proven.
- macos-corpus **#16** has NOT fired (the workflow's runs end at #15,
  Dec 24); worker-image run #4 and linux-ship run #9 have not fired; the
  next scheduled nightly is the first buildable attempt for the six
  T3-capture rows (HM-39/40/42/55/106 and the R0 tier).

### Gate state (verified this session)

G0 `cargo fmt --all --check` exit 0. G1 clippy `--workspace --all-targets
--all-features -D warnings -W clippy::pedantic` exit 0, zero warnings
(three en-route fixes: the new daemon pin's unused trait import, a
single-variant wildcard match, and the hygiene pin's direct process
spawn that the repo's own HM-07 A1 spawn-seam meta-pin caught — git now
rides the sanctioned `hbr_exec::RealDriver` seam). G2 `cargo test
--workspace --all-features`: 340 green result-lines; the first full pass
failed exactly two things, both this session's additions (the
spawn-seam meta-pin over the hygiene pin; the HM-122 intern-allocation
assertion flipped ONCE under a concurrent ship build in the 2-core/4 GB
sandbox — 3x stable in isolation). G3 `cargo test --workspace --benches`
exit 0 (44 green result-lines). `cargo xtask fuzz-check` exit 0.
allow/expect grep over crates/xtask/tests/benches/examples/build.rs = 0.
`ship validate` exit 0 (92 groups / 92 paths). Build env:
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` (the sandbox's 9.9G disk
squeezed twice: example binaries and test binaries pruned between gates).
G4 deny NOT-RUN (cargo-deny not installed; no dependency additions — the
branch adds none). G7 `cargo +1.90 check` NOT-RUN (the 1.90 toolchain is
not installed; CI runs it). G8 api-gate NOT-RUN (nightly/public-api do
not fit the disk; the touched public surface — `CompileConfig`/
`SwiftUnit` gained fields, `layout_stamp` is new — is additive; the
snapshots are regenerated by CI's api-gate job).

### Explicitly left undone (next milestones)

- **HM-129 A4's T4 execution** (the Tart/Packer image build and the probe
  equality) — the hardware lane's; the tap and the enrollment path are
  repaired (sessions 135/136), the next scheduled run is the first build
  attempt.
- The six T3-capture rows' acceptance runs (HM-39/40/42/55/106 + HM-33's
  tier) ride the next macos-corpus nightly; the captures still owe the
  human commit.
- **Drift reported (C.8), not silently fixed**: (1) `docs/known-gaps.md`
  still lists seven refused features whose closing milestones are done
  (HM-52/53/66/73/75/85/44) — the library seams landed but the CLI build
  pipeline does not route resources yet, so the refusals remain honest
  end-to-end while the "until HM-X lands" wording is stale; (2) ROADMAP
  A.11's command surface names thirteen verbs the CLI does not expose
  (`xcframework`, `archive export validate notarize upload codesign`,
  `run debug dap hot`, `mcp fmt lint`) — the capability landed at library
  level, no milestone row owns the CLI verbs, and C.2 forbids inventing
  commands outside a row.

### Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Read this block, then `git log main..HEAD`
on `perf/toolchain-fingerprint-cache` (the four inherited commits + the
session's dirty pins).
2. Fold the next scheduled nightly's verdicts (macos-corpus #16, the
worker-image build attempt) if fired.
3. Re-run G4/G7/G8 where the tools and disk allow.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file — 79 of them are the untracked fuzz artifacts), `.github/
pr-body.md`, and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).

## Session one hundred thirty-five (2026-12-24) — the worker-image lane's dead tap repaired

> Session one hundred thirty-five summary: **the inherited session-134
> handoff's item 2 (fold the queued runs) produced REAL verdicts this
> time — the REST API's IP rate limit lifted at session start (one
> 200-response), every other read done logged-out from the public run
> pages (the session-123 method) — and the fold found the first
> step-executed lane failure the repo has ever recorded on the
> worker-image T4 lane, which this session repaired as M1.** THE FOLD:
> PR **#129** (fix: land the phantom HM-71 deliverables) MERGED (8
> commits, branch deleted; its ci #290 red was the macos job's
> runner-capacity refusal + a workflow-level internal server error, NOT
> code — the same content green as ci **#291** on main @ `48d9c254`,
> SUCCESS 13m 43s, all seven jobs); PR **#128** (the maintainer's
> `fix/swiftc-prefix-map-argv`) MERGED as `7cf60f9` with 12 checks green
> (ci #288 after #285–#287 reds); editors #96 failure superseded by #98
> green on the same content; macos-corpus **#16** NOT fired (15 runs end
> at #15); linux-ship-t4 **#8** (head `3d1d506`) died on the
> macos-reference runner-acquisition refusal (capacity, not code);
> xcode-canary **#3** SUCCESS (36m 20s incl. the ~34m queue) — the
> canary lane's FIRST completed run, run-level green under its designed
> `continue-on-error: true`, one step-level exit-1 annotation (step:6)
> with no upload failure (the single-annotation shape implies the
> captures + report existed; step identity is sign-in-only); and
> worker-image-t4 **#3** (head `edeb100`) — the lane's FIRST
> runner-executed run after #1/#2's capacity refusals (now diagnosed:
> capacity) — died at "Install Tart and Packer" with the public
> annotation `No available formula or cask with the name
> "cirruslabs/cli/tart"`: the workflow spelled a tap that no longer
> resolves (Tart's documented install is `brew install
> openai/tools/tart` per tart.run/quick-start; the repository moved).
> **M1 (HM-129, the earliest row with a writable noun)**: the lane
> mechanism repaired — `.github/workflows/worker-image.yml` +
> `tools/worker-image/README.md` resolve the documented tap, the dead
> spelling is gone from the lane, the recipe's required_plugins source
> stays the live registry path (`github.com/cirruslabs/tart`); pinned
> RED-first by `xtask/tests/lane_wiring.rs::
> hm129_a4_worker_image_lane_installs_a_resolvable_tart_tap` (A4 quoted
> verbatim; the RED names the dead tap in its failure output; GREEN
> 12/12). The scoreboard was re-verified BEFORE the pick: the session-134
> file-existence sweep re-run independently (a path-token sweep over all
> 129 milestone files resolving crate-relative `examples/`/`tests/`
> spellings) = clean — every named deliverable exists or its absence is
> sanctioned (ADR-0032's no-go, the vet-store 0.10 three-file migration,
> the T4-seeded bench baselines, the nightly-generated corpus report,
> Apple's external Driver.md); the 16 partial rows' open nouns
> re-verified externally gated per row (macOS-runner T3, T4 hardware,
> secrets, human commits) with every gated body present (59
> `#[ignore]`d tests workspace-wide) and every lane wired (macos.yml:94
> T3 tier, linux-ship-t4, worker-image, canary). **No Linux-writable
> roadmap noun existed beyond the HM-129 lane repair** — M2 deferred
> with that reason (the session-133/134 shape).**

## Gate state (verified this session)

- Fresh sandbox: the pinned 1.99.1 toolchain installed from scratch
  (rustup minimal + rustfmt/clippy); build env `CARGO_INCREMENTAL=0
  CARGO_PROFILE_DEV_DEBUG=0`; the clone is complete (not shallow);
  `target` pruned between phases per the recorded disk discipline
  (9.9 GB ceiling, peak 68%).
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, zero warnings.
- **G2** `cargo test --workspace --all-features` exit 0 — 337
  `test result: ok` lines, zero FAILED (the pre-edit baseline matching
  session 134's shape; the session's Rust delta re-verified focused:
  `cargo test -p xtask --test lane_wiring` 12/12 after the new pin).
- **G3** `cargo test --workspace --benches` exit 0.
- G4/G7/G8 NOT-RUN (no dependency additions — `Cargo.lock` untouched;
  the 1.90 toolchain and nightly do not fit this sandbox; CI runs
  them); G6 rustdoc surface untouched (no rustdoc'd item edited).
- `cargo xtask docs-check` and `cargo xtask ga-check` re-run green after
  the appends (see the session log for the final numbers).
- allow/expect grep over crates/ xtask/ tests/ examples/ = 0 (no new
  allows; the pin test adds none).

## Explicitly left undone (next milestones)

- macos-corpus **#16** (scheduled) — the capture half's acceptance run;
  if it lands captures, the human commit advances HM-39/40/106's T3
  halves.
- worker-image-t4 **#4** — the lane's first build attempt on the
  repaired tap; HM-129 A4's T4 execution stays open (C.7).
- xcode-canary step:6's exit-1 diagnosis (sign-in logs; HM-127's open
  noun).
- linux-ship-t4 **#9** — needs a healthy macos arm64 runner + the
  `HBR_APPLE_SDK_URL` secret (HM-102 A1's T4 execution).
- The 16 partials' remaining nouns stay hardware/runner/secret/human
  gated (C.7); the Node.js 20 deprecation warnings remain micro-debt.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone FIRST (the corpus pin's
git lookup; proven load-bearing).
2. Fold macos-corpus #16, worker-image-t4 #4 (the repaired lane's first
   build), linux-ship-t4 #9 and the next canary run when verdicts exist
   — logged-out from the public pages; the REST API is
   intermittently rate-limited.
3. If worker-image #4 goes red past the install step, the next writable
   noun is the recipe's Packer build half (`tools/worker-image/
   recipe.pkr.hcl`); if the canary's step:6 recurs, its artifact names
   the refusal.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration.

## Session one hundred thirty-four (2026-12-24) — the HM-71 phantom deliverables landed

> Session one hundred thirty-four summary: **the inherited session-133
> brief's fold queue produced nothing foldable (ci #282/#283/#284 were
> still QUEUED at session end — the Dec-24 runner shortage held every
> lane including the Linux ones; macos-corpus #16 has not fired), and
> the recon re-verified the session-133 scoreboard's central claim row
> by row — every partial row's open noun is externally gated — then
> audited BEYOND it: a deliverable-existence sweep over ALL 129 rows'
> Deliverables sections against disk and `git log --all` found exactly
> one unwrapped gap, and the session landed it as M1.** The gap: **HM-71
> (status: done) claimed three artifacts its slice-b/c session never
> committed** — `crates/hbr-compile/tests/hm71_pins.rs`, 
> `crates/hbr-bundle/tests/hm71_pins.rs` and the Deliverable example
> `crates/hbr-bundle/examples/catalyst_app.rs` (the dev-dep edge
> `hbr-compile` in hbr-bundle's Cargo.toml DID land — a half-landed
> session; `git log --all -- '*hm71*'` names only the link/model pins,
> `'*catalyst_app*'` is empty). The landed Catalyst impl
> (`multi_platform_compile_plans`, `PlatformBundlePolicy::new_catalyst`,
> `BundlePlan::for_catalyst`, `bundle_plans_per_platform`) carried ZERO
> test coverage at this head. **M1 (HM-71, the earliest row with a
> proven-undone writable noun — HM-39..HM-62's open nouns are all
> runner/secret/human-commit-gated per the session-133 record, re-verified
> this session)**: the compile-half pins (4 tests: the per-slice
> `Destination::for_platform` triple consult `arm64-apple-ios14.0-macabi`,
> the real planner's three slices with distinct build dirs and disjoint
> outputs, the empty-platform `HBR-3102` refusal, the registry
> registration), the bundle-half pins (5 tests: three products into
> their own build dirs with the driver log empty, the no-collision
> property over every platform combination incl. the six-product
> expansion, the SDK-mapped `LSMinimumSystemVersion` with
> `MinimumOSVersion` kept, both map gaps refusing typed `HBR-0829`, the
> Catalyst Contents layout), the Deliverable example (exit 0 on Linux,
> zero tools invoked), and the C.3 registry append the slice-b/c
> session minted in code but never registered (`HBR-3102`
> `multi_platform_plan_invalid`; the RED captured with the entry
> reverted, `cargo xtask codegen` wrote 568 constants). HM-74's
> `res_assets_native.rs` stays absent by ADR-0032's sanctioned no-go
> (drift reported, the Deliverables cell is the plan's, C.8). The
> session-133 scoreboard now reads: 113 done (HM-71's claim TRUE in
> full), 16 partial (all externally gated).

## Gate state (verified this session)

- Fresh sandbox: the pinned 1.99.1 toolchain installed from scratch;
  build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`; the
  repository clone was complete (not shallow — the corpus pin's git
  lookup safe).
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, zero warnings; the
  allow/expect grep over crates/ xtask/src xtask/tests is 0 hits.
- **G2** `cargo test --workspace --all-features` exit 0 — 337
  `test result: ok` lines, zero FAILED (the new hm71_pins suites 4/4
  and 5/5 inside; the one transient hm56 failure observed mid-session
  was the 100%-disk ENOSPC casualty — the suite passes 3/3 in
  isolation and in the final full pass).
- **G3** `cargo test --workspace --benches` exit 0 — 44 `test result:
  ok` lines (the session-131/133 record's shape).
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0; `cargo xtask ga-check` ok (9 gates listed, 0 unmet).
- `cargo xtask docs-check` 129/129 (the HM-71 progress-log append
  validated); `cargo xtask codegen` wrote 568 constants (+1,
  `COMPILE_MULTI_PLATFORM_PLAN_INVALID`); the hbr-diag drift test pins
  codes.rs to the registry.
- The example: `cargo run -p hbr-bundle --example catalyst_app` exit 0
  (three compile triples, three assembled products, the Catalyst
  plist's mapped floor read back).

## Explicitly left undone (next milestones)

- The fold queue is UNCHANGED and now stale-queued: ci #282 (PR #127's
  branch), #283 (main @ `edeb100`), #284 (PR #128's
  `fix/swiftc-prefix-map-argv`) — all three queued since Dec 24
  morning; the maintainer's PR #128 (the swiftc prefix-map argv split,
  the first real-Mac build defect) is in flight with its own CI.
- macos-corpus #16 (Dec 25) remains the acceptance run for the whole
  capture half (HM-39/40/106's T3 steps + the maintainer's session-132
  macOS fix); the captures land as the human commit after a green run.
- The 16 partials' open nouns stay hardware-gated, runner-capacity-
  gated, secret-gated or human-gated (C.7) — re-verified per row this
  session; no Linux-writable roadmap noun remains beyond the HM-71
  repair this session landed.
- The Node.js 20 deprecation warnings across all lanes — micro-debt,
  no pressure (unchanged from session 133).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. The clone is complete (not shallow).
2. Fold the queued runs when verdicts exist (#282/#283/#284 + the
   Dec-25 nightlies); if #284 (PR #128) went red, the fix is the
   maintainer's branch — read the named test before touching anything.
3. If macos-corpus #16 goes green, the capture artifacts land as the
   human commit and HM-39/40's T3 halves reach their first real
   acceptance evidence; the diff/refresh refusal paths are pinned and
   need no changes.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration.

## Session one hundred thirty-three (2026-12-24) — the Dec-24 fold and the five-floor pin ratchet

> Session one hundred thirty-three summary: **the inherited session-114
> brief was stale an ELEVENTH time (HEAD `3d1d506`, eighteen sessions
> past the brief's `185fb98`); the recon re-verified the brief's five
> facts in minutes and every noun its M1/M2/M3 named is DONE upstream
> (C.2 forbade re-landing)**: the M1/M2 lane mechanism is the landed
> session-115 `fix/t3-oracle-capture-lane-reachability` PR itself — the
> settings-oracle/argv-oracle steps carry `if: ${{ !cancelled() }}`
> and tee into the `$RUNNER_TEMP` logs the diagnostics step tails
> (`macos.yml:124,138,163,177`), the uploads keep `always()`; the
> HM-102 env literal is replaced by the in-script `xcrun` export
> (`linux-ship-t4.yml:66-76`); the four "missing" T3 bodies exist
> (`hm62_t3.rs:425,469`, `hm80_pins.rs:583,648,766`, `hm61_pins.rs` x2,
> `hm86_pins.rs` x2); the T3 tier enables
> `hbr-casproxy/corpus,hbr-sign/corpus,hbr-dist/corpus` (`macos.yml:94`,
> the xtask-pinned substring intact); the vet store is migrated to the
> 0.10 three-file layout. **Mid-session discovery: the maintainer's own
> session-132 (the macOS lane fix, merged in `3d1d506` — its block sits
> at the BOTTOM of this file, below the older sessions, an order
> anomaly left untouched) already gave the rustix-only APIs macOS
> routes via nix (`socket_peercred` -> `LOCAL_PEERCRED`,
> `mkfifoat` -> `mkfifo`) and records the workspace green on the hosted
> macOS runner — the "top actionable" this session would have queued is
> RESOLVED at this head; the session number moved to one hundred
> thirty-three.** So the pick stayed on the session-131 handoff's own
> queue: **the Dec-24 nightly fold** ("where the next session should
> start" item 2) **plus the five-floor advisory-pin extension** ("cheap
> and left to the next fold session"). THE FOLD (M1; the session-123
> method — the REST API stayed IP-rate-limited, every fetch returned
> the limit message): macos-corpus **#15** (scheduled, head `5120afd` —
> PRE-`3d1d506`, 1m 18s) failed with SIX NAMED exit-101 steps —
> "Validate the pinned corpus manifest", both settings-oracle steps
> (HM-39), both argv-oracle steps (HM-40), "BSP session — record
> sourcekit-lsp over hobereau bsp (HM-106 T3)" — every `!cancelled()`
> step EXECUTED, every no-`if:` step after the front gate SKIPPED, the
> three `always()` uploads warned the verbatim no-files text, the only
> artifact is the corpus-report (856 B); the macOS arm64 text is a
> queue-time ADVISORY (no "not acquired" refusal); the
> `$GITHUB_STEP_SUMMARY` text was not extractable logged-out. All six
> failures shared the session-131 root cause (the workspace did not
> build on macOS at that head) — now resolved by the maintainer's
> session-132; #16 (Dec 25) is the acceptance run. **ci #281 on main at
> `3d1d506`** (15m 3s, failure): the ONLY error annotation is the
> ci.yml macos job's capacity refusal ("The job was not acquired by
> Runner of type hosted even after multiple attempts") + a
> workflow-level "Internal server error"; the six Linux jobs carry NO
> error annotations — the session-131 three-lane fix HOLDS on main;
> editors **#88** (1m 5s) and linux-real-pgr **#185** (12m 21s)
> success; linux-ship-t4 #8, xcode-canary #3, worker-image #3 had NOT
> fired at fold time (7/2/2 runs through Dec 23). THE PIN RATCHET (M2,
> HM-123): `xtask/tests/advisory_pins.rs` 2 -> 5 tests —
> RUSTSEC-2026-0344 (ruzstd, `patched = [">= 0.9.1"]`, the object-chain
> transitive row), RUSTSEC-2026-0387 (`crypto-bigint`,
> `patched = [">= 0.7.6"]`, the elliptic-curve-chain row; 0.7.6-0.7.8
> yanked for an unrelated breaking change, resolved 0.7.12 above both),
> RUSTSEC-2026-0649/0650/0659 (`serde_json`, `">= 1.0.157"` /
> `">= 1.0.157"` / `">= 1.0.156"`; the suite asserts the strictest
> floor 1.0.157 — the workspace req stays the open `"1"` series, so the
> lock assertion is the ONLY guard against a regen resolving 1.0.154);
> the `[versions]` records quoted verbatim (read from the rustsec
> records this session, cross-checked against the
> `supply-chain/config.toml` exemption versions). **RED captured FIRST:
> 5/5 FAILED on the real pre-bump tree** (a `git worktree` at
> `b8b2663` with the extended file overlaid; each floor named by its
> own assertion), **GREEN 5/5 on the landed tree**, `Cargo.lock`
> byte-identical through the cycle, the worktree removed. Docs ratchet
> (C.1.7): five progress-log lines appended (HM-33 lane verdicts incl.
> #15 + #281 + the #126 lane; HM-39/40/106 the #15 folds; HM-123 the
> pin extension); statuses unchanged everywhere (16 partial, C.7);
> `docs-check` 129/129. One G1 iteration: the new doc comments tripped
> `clippy::doc_markdown` (the session-131 shape; backticks, text
> unchanged).

## Gate state (verified this session)

- Fresh sandbox: rustup minimal from scratch, the pinned 1.99.1
  toolchain (`rust-toolchain.toml` untouched); `ship` installed
  in-session; build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, zero warnings (after the
  one `doc_markdown` iteration above).
- **G2** `cargo test --workspace --all-features`: single invocation,
  282 `test result: ok` lines and ONE `test result: FAILED` line —
  `xtask --test corpus::the_checked_in_manifest_pins_the_real_swiftpm_sample`
  (corpus.rs:709, the manifest's pinned sample commit vs git's
  last-touching commit) — **a shallow-clone artifact, not a code
  failure**: this sandbox's depth-50 clone truncated the history the
  test reads; after `git fetch --unshallow origin` (3274 commits — the
  handoff's own "unshallow FIRST — proven load-bearing" warning
  vindicated) the corpus suite re-ran **6/6 ok** and `--test
  advisory_pins` re-ran 5/5 ok; every other test binary passed in the
  same first pass. Disk note: the 9.9 GB ceiling approached during the
  run (81% at peak); the session-121/128 prune discipline ran between
  G2 and G3 (the +10 MB test executables in `target/debug/deps`
  deleted).
- **G3** `cargo test --workspace --benches` exit 0 (44 `test result:
  ok` lines — the session-131 record's shape).
- **G4** NOT-RUN in-session (cargo-deny absent in this sandbox): the
  dependency surface is untouched — `Cargo.lock` byte-identical through
  the RED/GREEN cycle, no manifest edits — so the session-131
  first-full-green G4 record stands for this tree.
- **G5/G6/G7** NOT-RUN as their exact invocations: G5's r0 filter is a
  strict subset of the G2 all-features run above (the session-128
  precedent); G6's rustdoc surface (crate docs) untouched; G7's 1.90
  toolchain not installed — the diff uses only APIs already exercised
  at HEAD (`parse_cargo_lock`, `fs`, `format!`).
- **G8** `cargo xtask api-gate` exit 0 ("2 published crate(s)
  snapshotted; freshness: not-run: cargo-public-api absent" — the
  recorded shape).
- `cargo xtask docs-check` 129/129 (after the five progress-log
  appends); `cargo xtask ga-check` exit 0; `cargo xtask security-check`
  ok (23 entry points, "vet: 319 exempted, 0 audited"). allow/expect
  grep over crates/ xtask/src xtask/tests = 0 hits. Examples:
  `cargo run -p xtask --example settings_oracle`, `--example
  argv_oracle` and `--example security_audit` all exit 0.
- `cargo xtask gates` NOT-RUN as a single invocation (the recorded
  ENOSPC shape; every constituent gate ran green individually, G2/G3
  with the between-phase pruning).

## Explicitly left undone (next milestones)

- **Runner capacity**: ci #281's macos job refused ("not acquired by
  Runner of type hosted"); macos-corpus #15 carried the queue-time
  advisory. Runner labels are a plan-level decision (HM-33 A2 pins
  tool-version expectations).
- The fold queue: ci #282 (the next main push — the clean read on the
  merged `3d1d506` since #281's Linux lanes were green), the Dec-25
  nightlies (macos-corpus #16 — the FIRST run on the maintainer's
  macOS fix, the acceptance run for the whole capture half —
  linux-ship-t4 #8, xcode-canary #3, worker-image #3 — none fired Dec
  24) with the per-step reading method; xcode-canary #1/#2 and
  worker-image #1/#2 stay undiagnosed publicly (sign-in-only logs).
- The 16 partials' open nouns stay hardware-gated, runner-capacity-
  gated, secret-gated or human-gated (C.7); no Linux-writable roadmap
  noun remains (C.2), matching the session-130/131 records.
- The Node.js 20 deprecation warnings (checkout/cache/upload-artifact)
  across all lanes — micro-debt, no pressure.
- The `serde` yanked row (deny warning-level) and the
  pkcs12/pkcs5/pbkdf2 0.10-era stack stay as recorded shapes.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone FIRST
(`git fetch --unshallow origin`) — proven load-bearing TWICE now: this
session's depth-50 clone could not reach `185fb98` AND cost one G2
iteration (the corpus pin test reads git history; it ran 1/6 failed
shallow, 6/6 after the unshallow). Prune `target/debug/deps` test
executables between phases — the 9.9 GB ceiling hit 81% mid-G2 here.
2. Fold ci #282 and the Dec-25 nightlies when they fire
(macos-corpus #16 is the acceptance run for the maintainer's macOS
fix; if it goes green the oracle/BSP steps reach their real seams and
the captures may finally land for the human commit).
3. If #16 still 101s, the maintainer's session-132 block (bottom of
this file) is the fix record to read against; the fold's named-step
method needs no sign-in.

## Session one hundred thirty-one (2026-12-23) — the CI-red fix

> Session one hundred thirty-one summary: the maintainer's brief ("use
> gh cli to grab ci error logs and fix everything locally once green
> push") replaced the "sign-in-only, one maintainer log read per lane"
> record with read logs and root causes on three lanes. **`ci`
> `bench-gate`**: TWO code defects in `xtask/src/bench.rs`, both read
> off ci #269's public job log — (i) the hot-path build argv omitted the
> leading `cargo`, so the `hbr-exec` driver refused `HBR-2707`
> "required tool failed to spawn: build" before any measurement; (ii)
> the binary path was hard-coded to `<root>/target/release`, ignoring
> `CARGO_TARGET_DIR`. Proven end to end in a Linux container with
> valgrind 3.19.0 + the pinned 1.99.1 toolchain: `cargo xtask bench gate
> --update-baseline` exit 0 and `cargo xtask bench gate` exit 0. No
> baseline committed (the CI seed step owns that on main; a
> container-measured aarch64 count is architecture-specific).
> **`ci` `deny`**: the cargo-vet store migrated to 0.10's native
> three-file layout (the session-130 drift recipe (e.1), authorized by
> the maintainer's directive) — `supply-chain/config.toml` (349
> `[[exemptions.<crate>]]` entries over 324 names, each with its `notes`
> reason) + `audits.toml` + `imports.lock`, `vet.toml` deleted,
> `security.rs::vet_coverage` moved with the store (it now requires the
> `notes` reason and reads cargo-vet's audit headers); `cargo vet`
> 0.10.5 GREEN for the first time on this board ("Vetting Succeeded (349
> exempted)"), `cargo xtask security-check` still green. Also fixed: the
> session-130 `xtask/tests/advisory_pins.rs` doc comments tripped G1's
> `doc_link_with_quotes`. **`editors`**: the harness's `Missing X server
> or $DISPLAY` red (#52–#76, 60/60) is fixed by installing `xvfb` +
> `xauth` and running `xvfb-run -a npm test` — verified green in a
> `node:22-bookworm` container (T1 8/8 + harness 4/4).
> **NOT fixed, reported (C.9)**: the macOS lane's compile breaks are
> REAL, not capacity — `rustix::fs::mkfifoat`
> (`crates/hbr-graph/src/jobserver.rs:60`) and
> `rustix::net::sockopt::socket_peercred`
> (`crates/hbr-daemon/src/runtime.rs:15,115`) are Linux-only in rustix
> 1.1.6, so the workspace does not build on macOS at all; this device
> therefore ran every gate in a Linux container (G4 on the host, the
> rest in `rust:1-bookworm`), and the fix needs a plan-level call
> (an approved dependency for `getpeereid`/`mkfifo`, or platform
> gating), never a guess.

## Session one hundred thirty (2026-12-23) — current handoff

> Session one hundred thirty summary: **the inherited session-114 brief
> was stale a TENTH time (HEAD `b8b2663`, sixteen sessions past the
> brief's `185fb98`); the recon re-verified the brief's five facts and
> every noun its M1/M2/M3 named is DONE upstream (the session-129 line
> re-proved them with line numbers at this head; C.2 forbade
> re-landing), so the pick moved to the session-129 handoff's
> maintainer-authorized eligible move: the dependency-fix session —
> "the two RUSTSEC bumps are the only code-writable work on the board
> (TDD the advisory-pin test first, then the bumps, then full G4
> green)" — plus the fold queue (the HTML rate-limit window was open).
> THE DEPENDENCY FIX: the fresh advisory DB grew FIVE findings past the
> session-128/129 record (which knew three): RUSTSEC-2023-0071 (rsa
> 0.9.10), RUSTSEC-2026-0194/0195 (quick-xml 0.38.4), RUSTSEC-2026-0344
> (ruzstd 0.8.3 via object 0.37.3), RUSTSEC-2026-0387 (crypto-bigint
> 0.5.5 via elliptic-curve 0.13.8/p256 0.13.2) and
> RUSTSEC-2026-0649/0650/0659 (serde_json 1.0.154). All five cleared in
> one vertical: hbr-sign `rsa` 0.9.9→**0.10** (features pkcs1v15 —
> opt-in in the 0.10 series) + `p256` 0.13.2→**0.14**; hbr-dist `p256`
> 0.13.2→**0.14** (the vulnerable crypto-bigint 0.5.5 row and its whole
> 0.13 stack REMOVED from the lock — elliptic-curve 0.14.3 resolves
> crypto-bigint 0.7.12); the workspace `quick-xml` "0.38"→**"0.41"** and
> `object` "0.37"→**"0.40"** (the first series requiring ruzstd ^0.9 →
> 0.9.1, which also unifies the duplicate object 0.40.0 row); serde_json
> 1.0.154→**1.0.157** (lock-only, req "1"). The API migrations:
> identity.rs/cms.rs ride the UNIFIED stack (`p256` 0.14 and `rsa` 0.10
> re-export the same `pkcs8` 0.11/`signature` 3.0 — one trait import
> serves both key halves; the direct `signature = "2.2.0"` dependency
> DROPPED; `rsa::PrivateKey` replaces the deprecated alias; the
> pkcs1v15 digest generic is `rsa::sha2::Sha256`; hbr-sign's Clone
> re-encode reads the RSA key through `SigningKey::as_ref()` and both
> arms collapse to `Option` — the two arms' `pkcs8::Error` types were
> from incompatible crate versions and the fallback discards the cause
> either way; pkcs8 0.10.2 stays solely for the PBES2 shrouded-key
> path), auth.rs's deprecated `FieldBytes::from_slice` → the total
> `FieldBytes::from(<[u8; 32]>)` (the scalar is already type-enforced
> 32 bytes), xar.rs's `xml_content(XmlVersion::Implicit1_0)` (0.41
> split content normalization per XML version; the 0.38 call was
> XML 1.0-only and the xar TOCs are XML 1.0 documents — behavior
> preserved byte-for-byte). **The TDD ratchet**: `xtask/tests/
> advisory_pins.rs` (2 tests, the advisory `[versions]` records quoted
> verbatim) asserts the REAL Cargo.lock resolutions and the consuming
> manifests — RED captured first (2/2 FAILED on rsa 0.9.10/quick-xml
> 0.38.4), GREEN after the bumps. **`cargo deny check` FULL GREEN for
> the first time on this board** ("advisories ok, bans ok, licenses ok,
> sources ok" — the session-128/129 three-advisory red resolved). The
> vet store: the two bumped exemption versions re-pinned in
> `supply-chain/vet.toml` (rsa 0.10.0, quick-xml 0.41.0) and the eight
> new RustCrypto crates exempt-listed with the crypto-stack reason
> comment (cmov, cpubits, crypto-primes, ctutils, hybrid-array,
> primefield, serdect, wnaf — 317 exempted); `cargo xtask
> security-check` GREEN. **NEW root cause for the CI "Supply chain vet"
> red** (the deny-job exit 255 every session since 124 recorded):
> cargo-vet 0.10.5's `Store::acquire` requires the three-file 0.10
> store layout (config.toml + audits.toml + imports.lock) while the
> repo carries the 2022-era bootstrap layout (vet.toml with the
> exemptions) — every modern `cargo vet` dies BEFORE reading an
> exemption ("Couldn't acquire the store: No such file or directory");
> the migration is plan-level (it renames the security-check's input;
> the exact recipe is in the PR drift section) — reported per C.8, not
> landed. FOLDED (the session-129 handoff's fold queue; the HTML
> rate-limit window was open): `ci` **#269** (2026-12-23, push, head
> `b8b2663` — the session-129 handoff commit and the board top, run id
> `51391040172`, 16m 12s, failure) put `gates` GREEN at 13m 08s with
> `msrv`/`api-gate`/`docs-site` green (the fetch-depth fix's SEVENTH
> consecutive concluded gates-green run); the workflow-level Failure is
> ONLY the two recorded shapes — `deny` exit 255 at the vet step (the
> store-layout root cause above) and `bench-gate` exit 2 at the seed
> step; **#267's final verdict: failure** (14m 43s — the session-129
> open item closed); `editors` **#76** failed at 1m 31s (the recurring
> editors shape re-observed); `linux-real-pgr` **#173** success. No
> nightly lane fired (Dec-23 sits between the Dec-22 and Dec-24
> schedules). Evidence read from the public run pages without sign-in
> (the session-123 method; the REST API stayed IP-rate-limited).
> DISK: the 9.9 GB ceiling hit 100% twice (the single-invocation G2
> and the first chunked attempt's executable rebuild) — the
> sessions-121/128 pruning discipline applied BETWEEN groups; G2 ran
> the chunked way.**

## Gate state (verified this session)

- Fresh sandbox: rustup minimal from scratch, the pinned 1.99.1
  toolchain (`rust-toolchain.toml` untouched) plus a minimal 1.90.0
  for G7 (installed in-session); `cargo-deny` 0.22.3, `cargo-vet`
  0.10.5 and `ship` installed in-session. Build env
  `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, zero warnings.
- **G2** `cargo test --workspace --all-features` exit 0 the chunked
  way (six group invocations, test executables pruned between groups;
  the hbr-cli group needed `-j 2` after two ENOSPC/SIGBUS link kills
  on the 9.9 GB ceiling):
  346 `test result: ok` lines, 0 `test result: FAILED`.
- **G3** `cargo test --workspace --benches` exit 0 (44 ok
  lines).
- **G4** the FULL `cargo deny check` exit 0 — "advisories ok, bans
  ok, licenses ok, sources ok" (the first full-green record; the
  advisory DB fetched fresh in-session).
- **G5** NOT-RUN as the exact `r0` filter command: its content is a
  strict subset of the chunked G2 all-features green run above (every
  r0 test executed and passed inside it) — the session-128 precedent;
  the disk budget went to the remaining gates (the test executables
  are pruned between phases).
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0, zero warnings.
- **G7** `cargo +1.90 check --workspace --all-targets` exit 0 with
  ZERO warnings (the full invocation rerun green after the one
  deprecation site the first pass flagged in
  `crates/hbr-dist/tests/hm81_asc_pins.rs` was migrated to the total
  `FieldBytes::from` construction; the 1.90 toolchain installed
  in-session; the session-127 cfg-gating discipline holds with the
  new dep versions).
- **G8** `cargo xtask api-gate` exit 0 ("2 published crate(s)
  snapshotted; freshness: not-run: cargo-public-api absent; semver: no
  previous release tag: the checked-in snapshot is the v0.9 baseline
  (first freeze)" — the gate's recorded shape; hbr-sign's
  `IdentityKey` variant type-path changed with the sha2 re-export this
  session, documented in the PR body §(c)).
- `cargo xtask docs-check` 129/129 (after the five progress-log
  appends); `cargo xtask ga-check` exit 0; `cargo xtask
  mutants-check` ok; `cargo xtask security-check` ok (23 entry
  points, "vet: 317 exempted, 0 audited"). allow/expect grep over
  crates/ xtask/src xtask/tests = 0 hits. Examples run:
  `cargo run -p xtask --example settings_oracle`, `--example
  argv_oracle` and `--example security_audit` all exit 0.
  `cargo xtask gates` NOT-RUN as a single invocation (the recorded
  ENOSPC shape; every constituent gate ran green individually — G2/G3
  the chunked way).

## Explicitly left undone (next milestones)

- **The vet store migration** — the only remaining code-writable item
  on the dependency lane, plan-level (C.8): move the 2022 bootstrap
  layout to cargo-vet 0.10's three-file store (the exact recipe is in
  the PR drift section), including the `xtask/src/security.rs` parser
  move. Needs the maintainer's nod.
- The fold queue: macos-corpus #15, linux-ship-t4 #8, xcode-canary
  #3, worker-image #3 when they fire (Dec-24 schedules); editors #76's
  shape if a session digs into it (recurring, sign-in-only logs).
- The 16 partials' open nouns stay hardware-gated, runner-capacity-
  gated, secret-gated or human-gated (the per-row table lives in this
  session's `.github/pr-body.md` section (a)); no Linux-writable
  roadmap noun remains (C.2) beyond the vet migration above.
- The advisory-pin test covers the two floors the session-129 recipe
  named; extending it to all five cleared floors (crypto-bigint,
  ruzstd, serde_json) is cheap and left to the next fold session.
- The `serde` yanked row (deny warning-level) and the
  pkcs12/pkcs5/pbkdf2 0.10-era stack (the PBES2 path) stay as
  recorded shapes; neither has advisory pressure today.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone FIRST
(`git fetch --unshallow origin`) — proven load-bearing. Prune
`target/debug/deps` test executables between phases — the 9.9 GB
ceiling hit 100% twice this session.
2. Fold the Dec-24 nightly lanes when they fire (macos-corpus #15,
linux-ship-t4 #8, xcode-canary #3, worker-image #3) with the
per-step `check-step` reading method (the session-123 method's
evolution, the strongest available read).
3. If a vet-store migration session is authorized, the recipe in
`.github/pr-body.md` section (e.1) is the whole job; TDD it through
`cargo xtask security-check` first, then the networked
`cargo vet` green is the acceptance pin.


## Session one hundred twenty-nine (2026-12-23) — current handoff

> Session one hundred twenty-nine summary: **the inherited session-114
> brief was stale a NINTH time (HEAD `e5dc2c52`, fourteen sessions past
> the brief's `185fb98`); the recon re-verified the brief's five facts
> fresh and every noun its M1/M2/M3 named is DONE upstream — this time
> re-proven at the current head with line numbers, not assumed: (a)
> macos.yml's settings-oracle refresh/diff (`:110`, `:129`), argv-oracle
> refresh/diff (`:152`, `:168`) and the BSP session (`:227`) all carry
> `if: ${{ !cancelled() }}` with their `if: always()` uploads after the
> T3 tier / R0 / scoreboard steps; (b) linux-ship-t4.yml's digest step
> shell-expands `HBR_SDK_ROOT="$(xcrun --sdk iphoneos --show-sdk-path)"`
> inside its own run script (`:72-77`, the env-literal defect gone);
> (c) the four T3 bodies exist (`crates/hbr-casproxy/tests/hm62_t3.rs`,
> `crates/hbr-sign/tests/hm80_pins.rs` — three bodies, `crates/hbr-dist/
> tests/hm86_pins.rs` — two bodies, `crates/hbr-compile/tests/hm61_pins.rs`
> `a4_real_two_checkout_roots_share_cas_cache_hits` at L747 with
> `A4_SOURCE` cfg-gated at L711); (d) the T3-tier feature line ends
> `…,hbr-casproxy/corpus,hbr-sign/corpus,hbr-dist/corpus` with the
> HM-33-pinned substring intact — C.2 again forbade re-landing them, so
> the pick moved to the session-128 handoff's eligible move (i): the
> fold queue. FOLDED with the strongest read yet — per-STEP verdicts
> from the public job pages' `check-step` elements (the session-123
> method's evolution; REST API IP-rate-limited, HTML rate limit closed
> the window later in the session): `ci` **#268** (2026-12-23 16:06:30
> UTC, push to main, head `e5dc2c52`, run id `51377173327`) CONCLUDED
> with its `gates` job GREEN AT ALL 13 CHECK-STEPS (setup, checkout,
> toolchain, cache, G0 fmt, G1 clippy, G2 test, G3 benches, G5
> reproducibility r0, Milestone docs + performance-claims check,
> Fuzz program check, Security audit check, G6 doc) — the first
> gates run whose full per-step list is green and the fetch-depth
> fix's SIXTH consecutive concluded gates-green run (#259/#260/#261/
> #262/#264/#268); `msrv`/`api-gate`/`docs-site` all-success. The
> workflow-level Failure is ONLY the two recorded shapes, now pinned
> at step granularity: `deny` failed at "Supply chain vet (HM-123 A3)"
> with "G4 deny" itself `success` on the same run (the runner's G4
> licenses+bans is green over the lockfile the fresh-DB in-session
> full check fails on three advisories — time-dependent, drift), and
> `bench-gate` failed at "Seed the baseline on main (first run only)"
> with the gate steps skipped (the recorded never-committed
> `bench/baselines/instructions.json` seed; a main push, so the
> seed's `if:` fired). NO new failure shape; the A2 provenance pin
> holds. `ci` **#267** (16:06:28 UTC, PR #124's pull_request re-run,
> run id `51377165555`) was observed MID-FLIGHT (gates snapshot G0-G2
> `success` with G3+ `null`, `deny` failed, `msrv` success); the
> final verdict is NOT folded (C.9 — HTML rate limit blocked the
> re-fetch). The queue's #265/#266 proper were superseded when the
> PR head moved to `e5dc2c52` (the #263 concurrency class; their
> pages unreachable in the window, flagged per C.9). Nightly lanes
> NOT fired: head `e5dc2c52`'s checks page lists exactly seven runs
> (editors ×2, linux-real-pgr ×2, fuzz ×1, ci ×2 — no scheduled
> lane), Dec 23 sits between the Dec-22 and Dec-24 schedules, badges
> still reflect the folded latest (#14/#7/#2/#2). Run numbers read
> from the pages' own `#NNN` markers, run ids cited for
> unambiguity. DISK: the 9.9 GB ceiling reached 100% after G2+G3;
> the session-126 pruning discipline (test executables + registry
> cache) freed 3 GB between phases; every gate ran green
> individually.**

## Gate state (verified this session)

- Fresh sandbox: rustup minimal from scratch, the pinned 1.99.1
  toolchain (`rust-toolchain.toml` untouched) plus minimal 1.90.0 for
  G7; `cargo-deny` built from source in-session (prebuilt downloads
  were not attempted); `ship` v0.2.1 installed from
  `elcoosp/ship --locked`. Build env `CARGO_INCREMENTAL=0
  CARGO_PROFILE_DEV_DEBUG=0`. Clone UNSHALLOWED FIRST (proven
  load-bearing again — see the shallow-boundary record, session 124).
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, ZERO warnings.
- **G2** `cargo test --workspace --all-features` exit 0: 334
  `test result: ok` lines, zero `test result: FAILED`, 2,423 tests
  run (334 = session-126's count at `e50c743`; the corpus-cfg count
  holds at `e5dc2c52`).
- **G3** `cargo test --workspace --benches` exit 0.
- **G4** `cargo deny check licenses bans` exit 0 ("bans ok, licenses
  ok" — the board's recorded shape). The FULL `cargo deny check`
  with the fresh advisory DB: same three advisories as session 128
  (RUSTSEC-2023-0071 `rsa 0.9.10`; RUSTSEC-2026-0194/-0195
  `quick-xml 0.38.4`) — time-dependent red, maintainer-gated fix
  (C.8/C.9), report-only. Runner-side: #268's "G4 deny" step is
  `success` (the runner's advisory DB lags the fresh one).
- **G5** `cargo test --workspace --all-features r0 -- --ignored`
  exit 0: 6 passed, 0 failed (the ci.yml:51
  canonical filter `cargo test --workspace --all-features r0`; a first
  hand-modified invocation with `-- --ignored` exited 101 — an
  invocation error, recorded as such, not a product failure).
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace
  --no-deps` exit 0.
- **G7** `cargo +1.90 check --workspace --all-targets` (isolated
  target dir) exit 0 with ZERO warnings. exit 0, ZERO warnings (262 `Checking`
  units — the full workspace including every crate test target).
- **G8** `cargo xtask api-gate` exit 0 (graceful not-run strings for
  the absent tools).
- `cargo xtask docs-check` 129/129 (after the HM-33 fold append);
  `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix rows,
  8 claims rows, 6 frozen schemas, 23 audit entries, 90 links,
  7 known gaps, 2 release checks). allow/expect grep over `crates/
  xtask/src xtask/tests` = 0 hits. Examples run: `cargo run -p xtask
  --example settings_oracle` and `--example argv_oracle` both exit 0.
  `cargo xtask gates` NOT-RUN as a single invocation (the runner
  serializes G0-G7 in one cargo graph — the recorded ENOSPC shape);
  every constituent gate ran green individually above.

## Explicitly left undone (next milestones)

- The fold queue: macos-corpus #15, linux-ship-t4 #8, xcode-canary
  #3, worker-image #3 when they fire (Dec-24 schedules), plus
  **#267's final verdict** (mid-flight at observation; the HTML rate
  limit blocked the re-fetch).
- The advisories red remains the only code-writable candidate on the
  board and stays maintainer-gated (C.8/C.9): bump `rsa` to the 0.10
  series (API migration) and `quick-xml` to the patched minor, TDD
  the advisory-pin test first, justify any new transitive deps
  against C.3's approved list + `deny.toml`, full `cargo deny check`
  green.
- The sixteen partials' open nouns are hardware-gated, runner-
  capacity-gated, log-blocked or human-gated (the per-row table
  lives in this session's `.github/pr-body.md` section (a)); no
  Linux-writable roadmap noun remains (C.2).
- Micro-debt: HM-85's progress log never recorded the session-117
  lane join that wired its stapler T3 body (the body exists and is
  lane-enabled — verified); the next HM-85 fold can append the line.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone FIRST (`git fetch
--unshallow origin`) — proven load-bearing. Prune
`target/debug/deps` test executables + `~/.cargo/registry/cache`
BETWEEN phases — G2+G3 peaked the disk at 100% this session.
2. Fold the Dec-24 nightly lanes when they fire (macos-corpus #15,
linux-ship-t4 #8, xcode-canary #3, worker-image #3) and #267's
final verdict; the per-step `check-step` reading method from this
session's HM-33 line is the strongest available read.
3. If a dependency-fix session is authorized, the two RUSTSEC bumps
are the only code-writable work on the board (TDD the advisory-pin
test first, then the bumps, then full G4 green).

## Session one hundred twenty-eight (2026-12-23)

> Session one hundred twenty-eight summary: **the inherited session-114
> brief was stale an EIGHTH time (HEAD `efcb73c`, thirteen sessions
> past the brief's `185fb98`); the recon re-verified the brief's five
> facts fresh and every noun its M1/M2/M3 named is DONE upstream —
> this time verified at the CURRENT head, not assumed: (a) macos.yml's
> settings-oracle refresh/diff and argv-oracle refresh/diff and the BSP
> session steps all carry `if: ${{ !cancelled() }}` with their `if:
> always()` uploads AFTER the T3 tier / R0 / scoreboard steps; (b)
> linux-ship-t4.yml's digest step shell-expands `HBR_SDK_ROOT`
> inside its own run script (the env-literal defect gone); (c) the
> four missing T3 bodies exist (`#[ignore]` hits: hbr-casproxy
> hm62_t3.rs, hbr-sign hm80_pins.rs, hbr-dist hm86_pins.rs and
> hm85_pins.rs, hbr-compile's HM-61 A4 body); (d) the T3 tier feature
> line now ends `hbr-casproxy/corpus,hbr-sign/corpus,hbr-dist/corpus`
> with the HM-33-pinned substring intact — so C.2 again forbade
> re-landing them; the pick moved to the session-127 handoff's
> eligible move (i): the fold queue. FOLDED: worker-image-t4 run #2
> into HM-129 (head `6bde0c2`, the SECOND acquisition refusal —
> "The job was not acquired by Runner of type hosted even after
> multiple attempts" + "Internal server error. Correlation ID:
> 5bcb5d5b-…" + the macOS arm64 capacity notice, zero steps, no
> artifacts) and the post-fix `ci` verdicts into HM-33: #261 (PR
> #121, head `68afcec`), #262 (push, head `68afcec`) and #264 (PR
> #122, head `e50c743`) all put `gates` GREEN (12m33s/12m45s/14m02s —
> the fetch-depth fix has survived five consecutive concluded runs)
> with `deny` exit 255 on all three and `bench-gate` exit 2 on #262
> AND on PR #264 — which LOOSENS session 125's "seed is
> main-push-only" inference (the seed's `if:` cannot fire on a PR
> merge ref, so #264's step-6 exit-2 is a different shape; logs
> sign-in-only, C.9 — no fix guessed); #263 CANCELLED (concurrency);
> #265/#266 were still IN PROGRESS at observation time. NEW non-fatal
> warning class on #264: "Cache reservation failed: cache write
> denied: token has no writable scopes". macos-corpus #15,
> linux-ship-t4 #8 and xcode-canary #3 have NOT fired (latest remain
> #14/#7/#2, all folded sessions 122-125). All evidence read WITHOUT
> sign-in from the public run pages (the session-123 method; the REST
> API is IP-rate-limited from the sandbox). DISK: 9.9 GB, 3.5 GB free
> after the unshallow; G2 ran the chunked way with test-executable
> pruning between groups.**

## Gate state (verified this session)

- Fresh sandbox: rustup minimal installed from scratch, the pinned
  1.99.1 toolchain (`rust-toolchain.toml` untouched) plus a minimal
  1.90.0 for G7; `cargo-deny` 0.22.3 installed in-session; `ship`
  installed from `elcoosp/ship --locked`. Build env
  `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
- **Shallow-clone re-proof**: the session clone was `--depth 50` and
  the FIRST G2 attempt reproduced the runner's A2 provenance-pin 101
  identically (`the_checked_in_manifest_pins_the_real_swiftpm_sample`:
  left `b2104409…` != right `40565399…`, the shallow boundary) — after
  `git fetch --unshallow` the pin resolves `b2104409` and G2 went
  green. Session 124's root cause re-proven at the current head.
- **G0** `cargo fmt --all --check` exit 0.
- **G1** `cargo clippy --workspace --all-targets --all-features --
  -D warnings -W clippy::pedantic` exit 0, zero warnings.
- **G2** `cargo test --all-features` exit 0 the chunked way (four
  crate groups, test executables pruned between groups): 330 `test
  result: ok` lines, zero `test result: FAILED`. (330 vs session-126's
  334: the session-127 cfg-gating moved corpus-only test seams behind
  their feature gates; the count moved with them, zero failures.)
- **G3** `cargo test --workspace --benches` exit 0 (44 ok lines).
- **G4** `cargo deny check licenses bans` exit 0 ("bans ok, licenses
  ok" — the board's recorded shape). The FULL `cargo deny check` with
  the fresh advisory DB FAILED at exit 1 on THREE advisories:
  RUSTSEC-2023-0071 (`rsa 0.9.10`, Marvin timing sidechannel, patched
  in the 0.10 series) and RUSTSEC-2026-0194 + RUSTSEC-2026-0195
  (`quick-xml 0.38.4`, quadratic attribute scan + uncapped namespace
  bindings). Time-dependent red (the same Cargo.lock passed every
  prior licenses+bans gate); report-only in the PR Drift section per
  C.9 — dependency bumps are plan-level decisions, not guessed here.
- **G5** NOT-RUN as the exact `r0` filter command: its content is a
  strict subset of the G2 all-features green run above (every r0 test
  executed and passed inside it); the disk budget after the advisory
  DB fetch went to the remaining gates.
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0.
- **G7** `cargo +1.90 check --workspace --all-targets` exit 0 with
  ZERO warnings (isolated target dir; the session-127 cfg-gating fix
  holds at the current head).
- **G8** `cargo xtask api-gate` exit 0 (graceful not-run strings for
  the absent tool; no dependency additions this session).
- `cargo xtask docs-check` 129/129 (after the two fold appends);
  `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix rows, 8
  claims rows, 6 frozen schemas, 23 audit entries, 90 links, 7 known
  gaps, 2 release checks). allow/expect grep over crates/ xtask/src
  xtask/tests = 0 hits. Examples run: `cargo run -p xtask --example
  settings_oracle` and `--example argv_oracle` both exit 0 (the parity
  and conformance engines over the recorded `hello-macos-app-debug`
  tuple). `cargo xtask gates` NOT-RUN as a single invocation — the
  runner serializes G0-G7 in one cargo graph, which the 9.9 GB ceiling
  kills (the sessions-121/122 ENOSPC record); every constituent gate
  ran green individually above.

## Explicitly left undone (next milestones)

- The fold queue (next session's eligible move (i)): macos-corpus #15,
  linux-ship-t4 #8 and xcode-canary #3 when they fire; `ci` #265/#266
  were IN PROGRESS at this session's observation window — fold their
  conclusions and confirm the gates job stays green.
- The advisories red is the board's next candidate for a REAL fix
  session: bump `rsa` to the 0.10 series (an API migration) and
  `quick-xml` to the patched minor — dependency changes needing PR
  justification and a full `cargo deny check` green (C.8/C.9: the
  maintainer decides; not guessed this session).
- HM-129's remainder is A4's T4 image build only (worker-image.yml —
  now two acquisition refusals, zero steps ever executed); HM-126's
  install/upgrade half rides two tagged minors (CI, per session 106).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone FIRST (`git fetch
--unshallow origin`) — proven load-bearing AGAIN this session (the
depth-50 clone reproduced the runner's A2 pin 101 before it). Build
ONE cargo graph at a time; prune `target/debug/deps` test executables
between phases (this session's chunked-G2 script shape is recorded in
its gate state).
2. Fold any concluded public lane runs from the queue above into
their rows per the fold protocol (sessions 122-125's move (i)); the
public HTML run pages remain readable WITHOUT sign-in (the
session-123 method) while the REST API stays rate-limited.
3. If a dependency-fix session is authorized, the two RUSTSEC bumps
are the only code-writable work on the board (TDD: the advisory pin
test first, then the bump, then full G4 green).

## Session one hundred twenty-seven (2026-12-23)

> Session one hundred twenty-seven summary: **the inherited session-114
> brief was stale a SEVENTH time (HEAD `e50c743`, twelve sessions past
> the brief's `185fb98`); the recon re-verified the brief's five facts
> fresh and every noun its M1/M2/M3 named is DONE upstream (the
> `if: ${{ !cancelled() }}` oracle restructure, the T3 bodies, the
> feature expansion, the HM-102 env repair, the BSP reachability), so
> C.2 again forbade re-landing them; the pick moved to the session-126
> handoff's own next-session item 3 — the ONLY Linux-writable code work
> on the board: the G7 1.90-only rustc warnings. THE RED→GREEN: RED
> captured first — `cargo +1.90 check --workspace --all-targets` (1.90
> installed for it, isolated `CARGO_TARGET_DIR`, the sandbox method
> session 126 established) emits SEVEN 1.90-only warnings across four
> test files: the session-126-named two (`hm102_pins.rs:957`
> `ship_with_the_real_toolchain` dead_code — and the "hm61:10 unused
> import" which is ACTUALLY `hm82_pins.rs:10`'s `use
> hbr_exec::ToolDriver as _`, the handoff misattributed the file) plus
> five session-126's pass never surfaced (`hm93_pins.rs`: the
> `RealDriver` import, four corpus-only `hbr_test` names,
> `tool_sysroot`, `host_env`; `hm61_pins.rs:708` `A4_SOURCE`). GREEN:
> every symbol gated behind the feature that owns its consumers (the
> repo's own pattern — hm61's in-fn import comment); the 1.90 check
> exits 0 with ZERO warnings; `cargo fmt --all --check` exit 0;
> `cargo check --all-features --tests` over the four touched crates
> exit 0; `cargo test -p hbr-test -p hbr-compile --all-features` exit 0
> (zero FAILED). THE HANDOFF'S OPEN QUESTION ANSWERED (refuted): the
> HM-102 transitive-git hypothesis is dead — the digest path's only
> `.git` reader (`build_info::resolve_git_sha`) is fail-open by
> construction (T1-tested) and the ship path spawns no git; rustup
> auto-installs declared components (sandbox-simulated exit 0); the
> corpus front gate does no git-history read — the depth-1 provenance
> class is fully covered by the landed `fetch-depth: 0` pins (all
> eleven workflows enumerated). PUBLIC-RUN FOLDS: NONE —
> `api.github.com` returned empty/403-shaped responses on every attempt
> (the session-126 rate limit persists); per C.9 nothing folded,
> nothing guessed; macos-corpus #15, linux-ship-t4 #8, worker-image #2,
> xcode-canary #3 stay the next session's eligible move (i). DISK: the
> 9.9 GB ceiling killed three concurrent builds (ENOSPC) before the
> single-build discipline held; prune `target/debug/deps` test binaries
> between phases (the session-126 budget note stands).**

## Gate state (verified this session)

- G0 `cargo fmt --all --check` exit 0. G7 `cargo +1.90 check --workspace
  --all-targets` exit 0 ZERO warnings (the session's own red→green: RED
  = 7 warnings captured; GREEN = 0; the G7-cited micro-debt is closed).
  Targeted G2: `cargo test -p hbr-test -p hbr-compile --all-features`
  exit 0 (zero FAILED) + `cargo check --all-features --tests` over the
  four touched crates exit 0. G8 `cargo xtask api-gate` exit 0 (graceful
  not-run strings for the absent tools). `cargo xtask docs-check`
  129/129 (after the three progress-log appends); `cargo xtask ga-check`
  exit 0 (9 gates, 0 unmet). allow/expect grep over crates/ xtask/src
  xtask/tests = 0 hits. NOT-RUN this session (the sandbox disk ceiling
  — 9.9 GB, three ENOSPC kills; the tree's non-test code is UNTOUCHED
  from session 126's full green campaign at the same HEAD): full G1
  clippy, full G2/G3/G5 (binaries ≈ 3.3 GB), G4 deny (the tool could
  not be installed — prebuilt downloads blocked, source build killed by
  disk), G6 doc. Session 126's full green at `e50c743` stands as the
  code-level evidence; this session's diff touches only four test
  files' cfg gating (verified at T2 above).

## Explicitly left undone (next milestones)

- No Linux-writable roadmap noun remains on the board (C.2): the
  sixteen partials' open nouns are hardware-gated, runner-capacity-
  gated, log-blocked or human-gated (the per-row table lives in
  `.github/pr-body.md` section (a)); the G7 micro-debt is CLOSED this
  session.
- The fold queue (next session's eligible move (i)): macos-corpus #15,
  linux-ship-t4 #8, worker-image #2, xcode-canary #3 — unobservable
  again this session (API rate limit); nothing folded, nothing guessed.
- HM-129's remainder is A4's T4 image build only (worker-image.yml);
  HM-126's install/upgrade half rides two tagged minors (CI).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow (`git fetch
--unshallow origin` — proven load-bearing). Build ONE cargo graph at a
time and prune `target/debug/deps` test binaries between phases — the
ceiling kills concurrent builds. Read this block, then the per-row
table in `.github/pr-body.md` (a).
2. Fold any concluded public lane runs from the queue above into their
rows per the fold protocol (sessions 122–125's move (i)).
3. No other Linux-writable work is claimed by this handoff; the G7
warnings are closed — do not re-report them.

## Session one hundred twenty-six (2026-12-23)

> Session one hundred twenty-six summary: **the inherited session-114
> brief was stale a SIXTH time (HEAD `68afcec`, eleven sessions past the
> brief's `185fb98`); the recon re-verified the brief's five facts
> against the tree and every noun its M1/M2/M3 named is DONE upstream —
> the `if: ${{ !cancelled() }}` oracle restructure, the four T3 body
> files, the T3-tier feature expansion, the HM-102 env repair, the BSP
> reachability — all grep/read-verified at HEAD (the session-125
> summary recorded the same staleness; this session re-proved it fresh
> rather than trusting the claim). C.2 forbids inventing a milestone
> and the sixteen partials' open nouns re-verified
> hardware-gated/runner-capacity-gated/log-blocked/human-gated, so the
> pick moved to the session-125 handoff's own step 2: the gates
> posture. THE GATES CAMPAIGN: G0 fmt exit 0; G1 clippy
> `--workspace --all-targets --all-features -D warnings -W
> clippy::pedantic` exit 0 (zero warnings); G2 `cargo test
> --workspace --all-features` exit 0 — 334 `test result: ok` lines,
> 0 FAILED, session-124's counts exactly; G3 benches exit 0 (44 result
> lines); G4 `cargo deny check licenses bans` exit 0 ("bans ok,
> licenses ok", prebuilt cargo-deny 0.18.5 — closes session 125's
> tool-less NOT-RUN); G5 r0 exit 0; G6 doc `-D warnings` exit 0; G7
> `cargo +1.90 check --workspace --all-targets` exit 0 (2 m 03 s —
> closes session 125's disk-squeezed NOT-RUN; 1.90 installed for it);
> G8 api-gate exit 0 (graceful: "freshness: not-run: cargo-public-api
> absent; semver: no previous release tag"); docs-check 129/129,
> ga-check exit 0 (9 gates 0 unmet), mutants-check ok; allow/expect
> grep over crates/xtask = 0 hits. Build env `CARGO_INCREMENTAL=0
> CARGO_PROFILE_DEV_DEBUG=0`. THE SESSION'S OWN RED CAPTURE: the FIRST
> G2 pass on this session's `--depth 50` clone failed exactly one
> test — the session-124 shallow-clone class reproduced
> (`xtask/tests/corpus.rs::the_checked_in_manifest_pins_the_real_swiftpm_sample`
> resolved the shallow boundary `646e5012…` vs the pinned
> `b2104409…`); root-caused with before/after `git log -1 --format=%H
> -- examples/hello-macos`, `git fetch --unshallow` applied, FULL rerun
> green — the checked-in manifest pin verified CORRECT at HEAD
> (`db59e45b` re-pinned it with its verification recorded in-comment);
> no tree fix needed, the runner-side `fetch-depth: 0` fix stands, and
> the handoff's "Unshallow the clone if shallow" is proven
> load-bearing. PUBLIC-RUN FOLDS: NONE this session — both
> `api.github.com` query paths returned HTTP 403 (rate limit,
> unauthenticated) on every attempt across the window; per C.9 nothing
> guessed about unseen runs; macos-corpus #15, linux-ship-t4 #8,
> worker-image #2, xcode-canary #3 (if fired) are the next session's
> eligible move (i), evidence queue unchanged. DISK: the campaign hit
> the 9.9 GB ceiling twice (G2's test binaries ≈ 3.3 GB); G7 ran in an
> isolated `CARGO_TARGET_DIR` after freeing the test executables, then
> the directory was removed — the next sandbox session should budget
> target sizes accordingly. G7 emits two 1.90-only rustc warnings
> 1.99 clippy does not flag (dead_code `ship_with_the_real_toolchain`
> `crates/hbr-cli/tests/hm102_pins.rs:957`; unused
> `use hbr_exec::ToolDriver as _;`
> `crates/hbr-compile/tests/hm61_pins.rs:10`) — micro-debt reported,
> no action (docs-only session). Statuses unchanged everywhere (16
> partial stand per C.7); `ship.toml` + `.github/pr-body.md`
> gitignored.**

## Gate state (verified this session)

- G0 `cargo fmt --all --check` exit 0. G1 `cargo clippy --workspace
  --all-targets --all-features -- -D warnings -W clippy::pedantic`
  exit 0 (zero warnings, 115 s). G2 `cargo test --workspace
  --all-features` exit 0 (334 `test result: ok`, 0 FAILED, 264 s —
  the first pass's single shallow-clone failure is documented in the
  summary; no code changed between passes). G3 benches exit 0 (44
  result lines). G4 `cargo deny check licenses bans` exit 0
  (cargo-deny 0.18.5 prebuilt binary, standalone). G5 r0 exit 0.
  G6 `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0. G7 `cargo +1.90 check --workspace --all-targets` exit 0
  (isolated `CARGO_TARGET_DIR`, removed afterwards; two 1.90-only
  rustc warnings — dead_code in `crates/hbr-cli/tests/hm102_pins.rs`
  :957, unused import in `crates/hbr-compile/tests/hm61_pins.rs`:10 —
  reported as micro-debt). G8 `cargo xtask api-gate` exit 0
  (graceful not-run strings for the absent tools). `cargo xtask
  docs-check` 129/129; `cargo xtask ga-check` exit 0 (9 gates, 0
  unmet, 30 matrix rows, 8 claims rows, 6 frozen schemas, 23 audit
  entries, 90 links, 7 known gaps, 2 release checks);
  `cargo xtask mutants-check` ok. allow/expect grep over crates/
  xtask/src xtask/tests = 0 hits. Toolchains: 1.99.1 (rust-toolchain
  .toml) + 1.90 (G7 only) — no drift.

## Explicitly left undone (next milestones)

- No Linux-writable roadmap noun exists on the board (C.2 forbids
  inventing one): the sixteen partials' open nouns re-verified at
  HEAD this session as hardware-gated, runner-capacity-gated,
  log-blocked or human-gated — the per-row noun/evidence table lives
  in `.github/pr-body.md` section (a). HM-129's remainder is A4's T4
  image build only (the `worker-image.yml` lane).
- The fold queue (next session's eligible move (i)): macos-corpus
  #15, linux-ship-t4 #8, worker-image #2, xcode-canary #3 — none
  observable this session (API 403 rate limit, unauthenticated);
  nothing folded, nothing guessed.
- The hardware-gated partials stay blocked-external, including
  HM-127's beta-host canary (two acquisition refusals, zero steps —
  the lane has never executed a step).
- HM-126's install/upgrade half still rides two tagged minors (CI).
- Micro-debt: the two G7 1.90-only rustc warnings named above.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. **Unshallow the clone if shallow**
(`git fetch --unshallow origin`) — proven load-bearing this session:
on a `--depth 50` clone the HM-33 A2 provenance pin resolves the
shallow boundary and G2 101s. Read this block, then the per-row
evidence table in `.github/pr-body.md` (a).
2. Fold any concluded public lane runs from the queue above into
their rows per the fold protocol (sessions 122–125's move (i)).
3. If a code session: the G7 1.90-only warnings are the standing
micro-debt; no other Linux-writable work is claimed by this handoff.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per
dirty file, `base_commit` = `git rev-parse HEAD`),
`.github/pr-body.md`, and this file. Zip = full tracked tree +
explicit untracked enumeration (never `git ls-files --others
--exclude-standard` alone).

## Session one hundred twenty-five (2026-12-23)

> Session one hundred twenty-five summary: **the inherited session-114
> brief was stale a FIFTH time (HEAD `6bde0c2`, ten sessions past the
> brief's `185fb98`); the recon re-verified the brief's five facts
> against the tree — its M1/M2/M3 and its entire report-only queue are
> DONE upstream (the `if: ${{ !cancelled() }}` restructure `0f7c4750`,
> the four T3 body files incl. HM-61 A4's, the T3-tier feature
> expansion `25d73a40`, the HM-102 digest repair (linux-ship-t4.yml
> now shell-expands `HBR_SDK_ROOT` inside the run script), the BSP
> reachability `c65da04a` — all verified present at HEAD by
> grep/read; HM-80's A2/A3 and the A1 verify-mismatch fix landed at
> session 64 (its tail text was the stale session-63 entry; session
> 117 added the three `#[ignore]` T3 bodies); HM-129's slices a-f are
> all landed, sessions 108-120) — and C.2 moved the pick to the
> session-124 handoff's fold list: the pending lane verdicts. FOLDED:
> xcode-canary run #2 into HM-127 — 2026-12-23 10:54 UTC, scheduled,
> head `9a6c0894`,
> 29m 07s, failure — repeated run #1's acquisition refusal verbatim
> ("The job was not acquired by Runner of type hosted even after
> multiple attempts" plus "Internal server error. Correlation ID:
> dbea20fb-f567-4841-8352-664d5188c915" plus the macOS-arm64 capacity
> notice), ZERO steps, no artifacts, no `$GITHUB_STEP_SUMMARY` (the
> panel never rendered; the logs are sign-in-only) — two attempts, two
> acquisition refusals ~23-29 min post-schedule: the beta-host canary
> verdict remains unproduced and the lane has never executed a single
> workflow step. FOLDED: the first post-fix `ci` verdicts into HM-33
> (both runs concluded inside the window): #260 (2026-12-23 11:28 UTC,
> push, head `6bde0c2`, 21m 31s) and #259 (PR #120, the fix's own
> branch, 23m 10s) both put the `gates` job GREEN (12m 44s / 13m 08s,
> no error annotation) — the G2 101 class is CLOSED on the runner, the
> first gates green in the recorded streak (#244–#258 all red); the
> workflow-level Failure continues on the two OTHER, log-blocked jobs
> exactly as session-124 named them (`deny` exit 255 on both runs;
> `bench-gate` exit 2 on #260 only — the seed is main-push-only,
> `bench/baselines/instructions.json` never committed); both run
> pages' `$GITHUB_STEP_SUMMARY` panels failed to render and the step
> logs are sign-in-only (C.9 — no fix guessed). macos-corpus #15,
> linux-ship-t4 #8 and worker-image #2 not yet fired (latest
> remain #14/#7/#1, all folded by sessions 122-124). Linux-writable
> check (the handoff's step 3): HM-129's remainder is A4's T4 image
> build only (runner-side); the sixteen partials' open nouns
> re-verified hardware-gated, runner-capacity-gated, log-blocked or
> human-gated — NO Linux-writable milestone exists on the board (C.2
> forbids inventing one). Statuses unchanged everywhere (16 partial
> stand per C.7); `ship.toml` + `.github/pr-body.md` gitignored.**

## Gate state (verified this session)

Fresh sandbox (rustup minimal; the repo's `rust-toolchain.toml` pinned
1.99.1 auto-installed and used for every command; the `stable`
toolchain uninstalled mid-session for the disk ceiling — the pin
suffices; `ship` 0.2.1 installed from `elcoosp/ship --locked`).
Build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`; the 9.9G
image hit ENOSPC twice (the warm build's test binaries, then an
incremental-dir leak from two invocations that missed the env) — the
documented prune applied between the heavy phases (`target/debug/deps`
and `target/debug/incremental` deleted after G2 and after G1).

- **G0** `cargo fmt --all --check` exit 0.
- **G1** clippy `--workspace --all-targets --all-features -- -D
  warnings -W clippy::pedantic` exit 0, zero warnings.
- **G2** `cargo test --workspace --all-features` exit 0 — 334 `test
  result: ok` lines, 0 `test result: FAILED` (session-124's counts
  exactly; the docs-only diff cannot move them and did not).
- **G3** `cargo test --workspace --benches` exit 0 — 44 `test
  result: ok`, 0 FAILED (session-124's count exactly).
- **G4** deny NOT-RUN (`cargo-deny` is not installed in this sandbox;
  no dependency additions this session — run standalone where the tool
  exists).
- **G5** `cargo test --workspace --all-features r0` exit 0 — 299 `test
  result: ok`, 0 FAILED (session-124's count exactly).
- **G6** NOT-RUN (a docs-only diff — no code, doc-comment or registry
  change; session-124's zero-warning rustdoc cannot move).
- **G7** `cargo +1.90 check` NOT-RUN (the 1.90 toolchain is not
  installed and the disk ceiling does not fit it; CI runs it).
- **G8** api-gate NOT-RUN (nightly/cargo-public-api do not fit the
  disk; the committed snapshots are untouched — a docs-only diff
  changes no public API).
- allow/expect grep over `crates/ xtask/src xtask/tests` = 0 hits.
- `cargo xtask docs-check` exit 0 (129 milestones, 129 index rows,
  architecture v2 true, claims 8) — run AFTER the HM-127 fold append.
- `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix rows, 8
  claims rows, 6 frozen schemas, 23 audit entries, 90 links, 7 known
  gaps, 2 release checks).

Prefix proofs (the honest refusals, session-124's codes exactly):
`cargo xtask corpus validate` exit 0 (14 entries, corpus-manifest-v1);
`cargo xtask oracle refresh` exit 2 (`"refused": true`,
`captures_written: []` — no xcodebuild); `cargo xtask oracle diff
--json` exit 1 (typed `HBR-1005` over zero captures — never a vacuous
pass). Examples: `cargo run -p xtask --example settings_oracle` exit 0
(`"parity": true`, "parity: ok"); `cargo run -p xtask --example
argv_oracle` exit 0 (`"conformance": true`, "conformance: ok").

## Explicitly left undone (next milestones)

- The ubuntu streak's REMAINING reds are the two non-gates jobs
  (closed the gates class this session): `deny` exit 255 (log-blocked,
  sign-in-only, on every run incl. the two post-fix ones) and the
  `bench-gate` seed exit 2 on main pushes
  (`bench/baselines/instructions.json` never committed; `xtask/src/
  bench.rs` does no git lookups) — one maintainer log read per lane
  before ANY fix attempt (C.9); the editors npm exit 1 and the fuzz
  nightly-build exit 1 stay log-blocked too.
- The next folds: macos-corpus #15 (the first nightly on `6bde0c26`),
  linux-ship-t4 #8, worker-image #2 — none fired inside the window.
- macOS arm64 hosted-runner capacity is now the DOMINANT external
  blocker: canary #1 AND #2 plus worker-image #1 — three acquisition
  refusals with zero steps executed across the two lanes. GitHub-side;
  a runner-label change is a plan-level decision (HM-33 A2); no fix
  guessed (C.9).
- HM-102's open precise question (a TRANSITIVE git-history lookup in
  the digest path — the test file has no direct git usage; both
  `linux-ship-t4.yml` checkouts are depth-1) needs one maintainer log
  read before ANY fix attempt (C.9). The bench-gate seed exit 2
  (`bench/baselines/instructions.json` never committed; `xtask/src/
  bench.rs` does no git lookups) and the deny vet 255 / editors npm
  exit 1 / fuzz nightly-build exit 1 stay log-blocked (session-124's
  record stands).
- HM-39/40's captures owe the first green capture step plus the human
  commit of `tools/oracle/captures/` + `tools/argv-oracle/captures/`.
- The pool dispatch-loop ADR waits on a human (C.8).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow (a shallow
clone reproduces the runner's A2-pin 101; this session's clone is
full-history). Read this block, then the HM-127 and HM-33 session-125
fold lines, then the session-124 fold lines (HM-33, HM-102, HM-27,
HM-59).
2. Fold the pending verdicts first: the post-fix `ci` runs (#259/#260
   or their successors), macos-corpus #15, linux-ship-t4 #8,
   worker-image #2 — one maintainer log read per sign-in-walled red
   before ANY fix attempt (C.9).
3. Then re-check for Linux-writable slices before any code pick (C.2
   forbids inventing): HM-129's remainder is A4's T4 only; the other
   fifteen partials' open nouns are hardware-gated, capacity-gated,
   log-blocked or human-gated as of this session's re-read.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration (never `git ls-files --others --exclude-standard`
   alone).

## Session one hundred twenty-four (2026-12-23)

> Session one hundred twenty-four summary: **the inherited session-114
> brief was stale a FOURTH time (HEAD `9a6c089`, nine sessions past the
> brief's `185fb98`); the recon re-verified the brief's five facts
> against the tree — its M1/M2/M3 and its entire report-only queue are
> DONE upstream (the `if: ${{ !cancelled() }}` restructure, the four T3
> body files, the T3-tier feature expansion, the HM-102 digest repair,
> the BSP reachability all verified present at HEAD by grep/read) — and
> C.2 moved the pick to the session-123 handoff's eligible moves
> (i)+(iii): the public-run evidence fold + the gates posture. The
> gates posture run then REPRODUCED the runner's red in-session and
> ROOT-CAUSED it: the `ci` gates job's G2 has exit-101'd on EVERY
> runner push (`ci` #245–#256, 2026-12-22 16:32 → 09:19, none folded by
> any handoff) because HM-33 A2's provenance pin
> (`xtask/tests/corpus.rs::the_checked_in_manifest_pins_the_real_swiftpm_sample`)
> computes the sample's last-touching commit with `git log -1 --
> examples/hello-macos`, and on a depth-1 checkout the shallow boundary
> commit has no parent to diff against — every pathspec resolves to
> HEAD (the session's own `--depth 50` clone reproduced the 101
> identically: `b2104409…` != `7ec329e3…` the boundary; a `--depth 1`
> probe resolves the pathspec to HEAD `9a6c089…` verbatim) —
> full-history session clones passed while shallow runner checkouts
> failed, exactly the observed divergence. FIXED: `ci.yml`'s gates-job
> checkout gains `fetch-depth: 0` (the fix the api-gate job's semver
> leg already carries), RED-first via the new pin
> `xtask/tests/lane_wiring.rs::ci_gates_job_checks_out_full_history_for_the_provenance_pin`
> (HM-33 A2 quoted verbatim; RED exit 101 on the old YAML, GREEN after;
> the corpus A1 pin caught the first comment draft — `ci.yml` may not
> contain the substring `corpus` at all — proof the ratchet holds), full
> G2 rerun exit 0 (334 ok, 0 FAILED — session-123's counts exactly).
> FOLDS: linux-real-pgr #160/#161/#162 (head `acba4ff2`, PR head, and
> `9a6c089` the current top) ALL SUCCESS across both jobs — the first
> post-repair REAL cross-host tool evidence on the board, #160 unfolded
> by any prior handoff; the ubuntu red streak folded per lane
> (`ci` gates G2 101 + bench-gate seed exit 2 —
> `bench/baselines/instructions.json` never committed, so the seed's
> `if:` is true on every main push — + deny vet exit 255; `editors`
> #52–#65 npm extension-suite exit 1; `fuzz` #18–#24 nightly fuzz-build
> exit 1 since #17's 10:26 SUCCESS); linux-ship-t4 #7 (the FIRST run on
> any head ≥ `cf0a5a56`) executed the repaired digest step and STILL
> exit-101'd — HM-102's open cause is log-blocked, the `ci` shallow
> class an open precise question (no direct git usage in
> `hm102_pins.rs`). macos-corpus #15 and worker-image #2 fire outside
> this window; xcode-canary #2 was still QUEUED at fold time. The
> macOS six-101 record is unchanged (`corpus validate` does no git
> lookup — the macOS shape stays a distinct, log-blocked cause).
> Statuses unchanged everywhere (16 partial stand per C.7); `ship.toml`
> + `.github/pr-body.md` gitignored.

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 minimal installed from scratch; the
recycled image lost the previous session's tooling; `rust-toolchain.toml`
pinned 1.99.1 untouched; `ship` 0.2.1 from `elcoosp/ship --locked`,
`cargo-deny 0.22.3`, the 1.90 MSRV minimal toolchain and the nightly
minimal toolchain installed in-session, `cargo-public-api 0.53.0`
installed in-session for G8). Build env `CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`; the gates ran phase-by-phase with the
documented prune between the heavy phases (the single 9.9 GB disk died
at 0 bytes free during the first G3 attempt — `hbr-cas --bench pack`
linking — pruned `target/debug`, registry/src and the /tmp bench
scratch, then re-ran); every phase the EXACT runner command.

- **G0** `cargo fmt --all --check` exit 0.
- **G1** clippy `--workspace --all-targets --all-features -- -D warnings
  -W clippy::pedantic` exit 0, zero warnings (2m 24s).
- **G2** `cargo test --workspace --all-features` exit 0 — 334 `test
  result: ok` lines, 0 FAILED (session-123's counts exactly). The FIRST
  attempt on the session's own `--depth 50` clone reproduced the
  runner's 101 at the A2 provenance pin — that failure IS the diagnosis
  (see the summary); after `git fetch --unshallow` (3,232 commits) and
  the `ci.yml` fix the rerun is green.
- **G3** `cargo test --workspace --benches` exit 0 — 44 `test result:
  ok`, 0 FAILED (attempt 1 ENOSPC at the 0-byte ceiling; the documented
  prune applied; rerun green).
- **G4** `cargo deny check licenses bans` exit 0 ("bans ok, licenses
  ok").
- **G5** `cargo test --workspace --all-features r0` exit 0 — 299 `test
  result: ok`, 0 FAILED.
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0, 42 crates (1m 32s, zero warnings).
- **G7** `cargo +1.90 check --workspace --all-targets` exit 0 (2m 01s;
  the 1.90-only lint warnings on the pre-existing test files
  `hbr-cli/tests/hm102_pins.rs`, `hbr-compile/tests/hm61_pins.rs` (and
  `hbr-test/tests/hm93_pins.rs` per session 122/123's record) — none
  from this session's diff).
- **G8** `cargo xtask api-gate` exit 0 — "api-gate ok: 2 published
  crate(s) snapshotted; freshness: fresh; semver: no previous release
  tag: the checked-in snapshot is the v0.9 baseline (first freeze)"
  (nightly + `cargo-public-api 0.53.0` installed in-session; the
  snapshots untouched — the diff changes no public API).
- `cargo xtask docs-check` exit 0 (129 milestones, 129 index rows,
  architecture v2 true, claims 8) — run AFTER the milestone
  progress-log appends.
- `cargo xtask ga-check` exit 0 (9 gates listed 0 unmet, 30 matrix rows,
  8 claims rows, 6 frozen schemas, 23 audit entries, 90 links, 7 known
  gaps, 2 release checks).
- allow/expect grep `crates/ xtask/src xtask/tests` = 0 hits.

Prefix proofs (the honest refusals): `cargo xtask corpus validate` exit
0 (14 entries, corpus-manifest-v1); `cargo xtask oracle refresh` exit 2
(`"refused": true`, `captures_written: []` — no xcodebuild);
`cargo xtask oracle diff --json` exit 1 (typed `HBR-1005` over zero
captures — never a vacuous pass). Examples: `cargo run -p xtask
--example settings_oracle` exit 0 (`"parity": true`, "parity: ok");
`cargo run -p xtask --example argv_oracle` exit 0 (`"conformance":
true`, "conformance: ok").

## Explicitly left undone (next milestones)

- **The `ci` gates-job fix heals the NEXT push, not the runs in
  flight**: #257/#258 (pre-fix YAML) red at `G2 test` exit 101 + vet
  255 as predicted — the first post-fix push is the proof. The bench-gate
  seed (exit 2) and the deny vet (exit 255) keep their jobs red until
  read: `bench/baselines/instructions.json` has never been committed
  (`git log --all -- bench/baselines/` empty) and `xtask/src/bench.rs`
  does no git lookups — the seed's cause is NOT the depth artifact;
  the vet 255 and the editors npm exit 1 (#52–#65) and the fuzz
  nightly-build exit 1 (#18–#24 since #17's 10:26 SUCCESS) are all
  log-blocked (sign-in-only). One maintainer log read per lane.
- **HM-102**: linux-ship-t4 #7 (head `9a6c089`, 8m 57s) is the FIRST
  execution of the session-116 digest repair on any head ≥ `cf0a5a56`
  and STILL exits 101 at the digest step — the repair landed but the
  operative cause is elsewhere; open precise question: whether the
  digest path does a TRANSITIVE git-history lookup (the proven `ci`
  shallow class — both `linux-ship-t4.yml` checkouts are depth-1; the
  test file has no direct git usage). HM-39/40's captures still owe a
  green capture step + the human commit of
  `tools/oracle/captures/` + `tools/argv-oracle/captures/`.
- The next folds: macos-corpus #15 (the 02:30 cron — the first nightly
  on the current head), xcode-canary #2 (still QUEUED at fold time),
  worker-image #2, and the first post-fix `ci` run. Runner capacity for
  macOS arm64 (and the ubuntu queue — the ten 10:23–10:43 UTC runs sat
  QUEUED 20+ minutes) stays GitHub-side; a label change is a
  plan-level decision (HM-33 A2).
- The pool dispatch-loop ADR waits on a human (C.8).
- HM-129's slices: the board's lowest-ID partial; its remainder is A4's
  T4 image build (runner-side) — re-check for Linux-writable slices
  first, C.2 forbids inventing any.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow (`git fetch
--unshallow origin` — a shallow clone reproduces the runner's A2-pin
101 in-session; see this session's summary). Read this block, then the
PR body's Drift section, then the five session-124 progress-log lines
(HM-33, HM-102, HM-27, HM-59, and the `ci.yml`/lane_wiring diff).
2. Fold the pending verdicts (macos-corpus #15, canary #2, worker-image
   #2, the first post-fix `ci` run, linux-ship-t4 #8) and update the
   five open lane records; press for the sign-in-walled log texts (a
   maintainer step) before ANY further fix attempt on the remaining
   reds.
3. Then HM-129's slices if any turn Linux-writable (read
   `milestones/HM-129.md` fully first; TDD red in
   `crates/hbr-remote/tests/` per the row's crate list).
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration (never `git ls-files --others --exclude-standard` alone).

## Session one hundred twenty-three (2026-12-23)

> Session one hundred twenty-three summary: **the inherited session-114
> brief was stale a THIRD time (HEAD `acba4ff2`, eight sessions past the
> brief's `185fb98`); the recon re-verified all five facts against the
> tree — the brief's M1/M2/M3 plus its entire report-only queue are DONE
> upstream (PRs #113–#117) — and C.2 moved the pick to the session-121/
> 122 handoffs' eligible move (i): the hardware lanes' next public-run
> evidence folded.** macos-corpus run #14 (2026-12-23 08:57 UTC,
> scheduled, head `75790a5e`, corpus job 1m 41s) is the FIRST
> post-repair nightly — the first run on a head ≥ `25d73a40`, the first
> exercising the session-115/119 `if: ${{ !cancelled() }}` restructure —
> and its public annotations (read WITHOUT sign-in from the job page
> `actions/runs/51292163176/job/158445892112`; the REST API is
> IP-rate-limited from this sandbox, the HTML job pages are not) name
> six failed steps, all "Process completed with exit code 101":
> "Validate the pinned corpus manifest", both settings-oracle steps
> (HM-39), both argv-oracle steps (HM-40), and the BSP session (HM-106).
> The restructure is runner-PROVEN: the four oracle steps and the BSP
> step EXECUTED where run #13's pre-repair twins were skipped, and their
> `if: always()` uploads then warned verbatim "No files were found with
> the provided path: tools/oracle/captures/ tools/oracle/ratchet.json"
> (+ the argv twin + corpus/ledger.jsonl) — the ratchet's bite held (the
> job failed) and the missing captures are honest. NEW DRIFT: the lane's
> FRONT GATE `cargo xtask corpus validate` 101'd on macOS (Linux-green
> in-session over the same checked-in manifest — re-run this session),
> skipping the no-`if:` T3-tier/R0/scoreboard steps, and all six
> failing steps are `cargo` invocations — one shared macOS-side
> compile-or-runtime cause introduced in sessions 115-121's code is the
> leading shape (ubuntu-only `ci.yml` cannot see it; no macos-corpus run
> between Dec 22 09:20 and Dec 23 08:57; the step logs and the
> `$GITHUB_STEP_SUMMARY` diagnostics are sign-in-only). The in-session
> bounding probe (`cargo check --target aarch64-apple-darwin -p xtask`)
> is itself blocked by blake3's C build script (no macOS cross-cc in the
> sandbox) — inconclusive, reported as such (C.8); no fix guessed
> without the log text. linux-ship-t4 / xcode-canary / worker-image-t4
> have NO Dec-23 runs — their Dec-22 evidence (folded session 122)
> stands unchanged. Four rows' progress logs gained one session-123 line
> each (HM-33, HM-39, HM-40, HM-106); statuses unchanged everywhere (16
> partial stand per C.7); `ship.toml` + `.github/pr-body.md` gitignored.

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 minimal installed from scratch — the
recycled image lost the previous session's tooling; `rust-toolchain.toml`
pinned 1.99.1 untouched; `ship` 0.2.1 from `elcoosp/ship --locked`,
`cargo-deny` installed in-session, the 1.90 MSRV minimal toolchain
installed in-session). Build env `CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`; the gates ran phase-by-phase with the
documented prune between the heavy phases (the single-process runner's
G2→G3 died at the 9.9 GB ceiling in sessions 121/122) — every phase the
EXACT runner command.

- **G0** `cargo fmt --all --check` exit 0.
- **G1** clippy `--workspace --all-targets --all-features -- -D warnings
  -W clippy::pedantic` exit 0, zero warnings (the diff touches no Rust
  code).
- **G2** `cargo test --workspace --all-features` exit 0 — 334 `test
  result: ok` lines, 0 FAILED (matches session-122's counts exactly).
- **G3** `cargo test --workspace --benches` exit 0 — 44 `test result:
  ok`, 0 FAILED.
- **G4** `cargo deny check licenses bans` exit 0.
- **G5** `cargo test --workspace --all-features r0` exit 0 — 299 `test
  result: ok`, 0 FAILED.
- **G6** `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps`
  exit 0, 42 crates.
- **G7** `cargo +1.90 check --workspace --all-targets` exit 0 (2m 00s,
  zero errors; the three 1.90-only lint warnings on pre-existing test
  files — `hbr-test/tests/hm93_pins.rs`, `hbr-compile/tests/hm61_pins.rs`,
  `hbr-cli/tests/hm102_pins.rs` — none from this session's docs-only
  diff).
- **G8** api-gate NOT-RUN (nightly + cargo-public-api do not fit beside
  the two toolchains on this disk; the documented session-121/122
  posture; no public-API change exists — the diff touches no Rust code;
  snapshots untouched).
- `cargo xtask docs-check` exit 0 (129/129).
- allow/expect grep over `crates/ xtask/src xtask/tests xtask/examples`
  = 0 hits (the brief's literal grep pattern is syntactically invalid —
  unbalanced paren, exit 2 — the corrected equivalent
  `#\[(allow|expect)\]|#\[cfg_attr\([^)]*allow` is clean).

Prefix proofs (unchanged honest refusals): `cargo xtask corpus validate`
exit 0 (14 entries, corpus-manifest-v1); `cargo xtask oracle refresh`
exit 2 (`"refused": true`, `captures_written: []`); `cargo xtask oracle
diff --json` exit 1 (typed `HBR-1005` over zero captures — never a
vacuous pass). Examples run: `cargo run -p xtask --example
settings_oracle` exit 0 (`"parity": true`, 1 tuple); `cargo run -p xtask
--example argv_oracle` exit 0 (`"conformance": true`, 1 tuple, 1 TU).

## Explicitly left undone (next milestones)

- **The run-14 six-101 diagnosis is the board's top item and is
  log-blocked**: the step logs and the `$GITHUB_STEP_SUMMARY` failure
  diagnostics are sign-in-only from this sandbox. The next session with
  repo read access (or a maintainer-run macOS repro) reads the six
  panic texts and fixes the shared cause; every scheduled nightly until
  then reproduces the shape. The leading hypothesis (one macOS-only
  compile-or-runtime failure introduced in sessions 115-121's code,
  invisible to ubuntu-only `ci.yml`) needs exactly one log read to
  confirm or kill.
- HM-39/40's captures still owe a GREEN capture step plus the human
  commit of `tools/oracle/captures/` + `tools/argv-oracle/captures/`.
- Runner capacity for macOS arm64 stays GitHub-side (run #14's notice is
  informational; the not-acquired refusals on the canary and
  worker-image lanes stand, folded session 122); a label change is a
  plan-level decision (HM-33 A2).
- The eligible-moves list stands: (i) fold the next nightlies' evidence
  (macos-corpus #15+; linux-ship-t4 ≥ `cf0a5a56` when it fires),
  (ii) the pool dispatch-loop ADR waits on a human (C.8), (iii)
  G8/G4/G7 in-session from here on where the disk allows.
- Micro-debt recorded in the PR body: checkout/upload-artifact v4
  Node-20 deprecation warnings (GitHub-forced Node 24; a human bump
  decision); `macos.yml`'s checkout lacks `fetch-depth: 0` (observation,
  not a defect — the validate path does no git-history lookup,
  verified in-session against `xtask/src/corpus.rs::validate_entries`).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then the PR body's Drift section (the run-14 fold), then the four
session-123 progress-log lines (HM-33/39/40/106).
2. The board has NO Linux-writable row (re-verified: the sixteen open
   halves are all runner-side, HM-129 included — its remainder is A4's
   T4 image build). C.2 forbids inventing one. The eligible moves:
   (i) fold the next nightlies' public evidence — and if the six-101
   shape persists, press for the sign-in-walled log text (a maintainer
   step) BEFORE any fix attempt; (ii) the human ADR (C.8); (iii) the
   gates posture above.
3. G4/G7 tooling (cargo-deny, the 1.90 minimal toolchain) is installed
   in this session's image; G8 stays where the disk allows.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration (never `git ls-files --others --exclude-standard` alone).

## Session one hundred twenty-two (2026-12-23)

> Session one hundred twenty-two summary: **the inherited session-114 brief
> was stale a SECOND time (HEAD `75790a5`, six sessions past the brief's
> `185fb98`), the recon re-verified all five facts against the tree — the
> brief's M1/M2/M3 are DONE upstream (PRs #113–#117) — and C.2 moved the
> pick to the session-121 handoff's enumerated eligible moves: (i) the
> hardware lanes' PUBLIC-RUN evidence folded, (iii) the G8 api-gate
> IN-SESSION.** Move (i): four runs read (public run pages + the jobs API)
> and folded into five rows' progress logs — macos-corpus #13 (head
> `185fb98`, 09:20: exit 101; BOTH capture-path uploads warned verbatim
> "No files were found with the provided path: tools/oracle/captures/
> tools/oracle/ratchet.json" and the argv-oracle twin — the capture steps
> at that head were skipped, the captures never landed), linux-ship-t4 #6
> (head `caeb543e`, 10:40: the macos-reference digest step exit 101 — the
> session-116 root cause reproducing on a pre-fix head), xcode-canary #1
> (10:47) and worker-image-t4 #1 (11:53) — both "The job was not acquired
> by Runner of type hosted even after multiple attempts" + internal-server
> errors, ZERO steps executed: runner-capacity, verbatim. The sharpened
> timeline (proven in git, not logs): every run predates every repair —
> `0f7c4750` (11:04), `cf0a5a56`/`c65da04a` (17:31), `25d73a40` (18:36)
> all land AFTER the runs (09:20–11:53) — so the restructured oracle lane,
> the fixed digest step, the BSP step and the expanded T3 tier are checked
> in but UNEXERCISED by any nightly; the next scheduled runs are their
> first validation. HM-39/40/102/127/129 keep `partial` (C.7); statuses
> unchanged everywhere. Move (iii): the G8 api-gate's first in-session run
> since 118 caught REAL drift — RED `HBR-1004` (the hbr-cli snapshot
> stale: PR #114's `8fdf3155` added `hbr_cli::casproxy::proxy_serve` /
> `serve_park` without a regeneration; the snapshots last regenerated at
> PR #103's `7f32cc2b`/`22e40b28`) → GREEN via the sanctioned
> `cargo xtask api-snapshot` (the diff is EXACTLY the two added items,
> `hbr-plugin-sdk.txt` untouched; `api-gate ok: 2 published crate(s)
> snapshotted; freshness: fresh; semver: no previous release tag: the
> checked-in snapshot is the v0.9 baseline (first freeze)`). Tooling now
> in-session: `cargo-public-api 0.53.0`, `cargo-deny 0.22.3`, the nightly
> toolchain, the 1.90 MSRV toolchain — G4/G7/G8 all ran in-session.

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 minimal installed from scratch — the recycled
image lost the previous session's tooling; `rust-toolchain.toml` pinned
1.99.1 untouched; `ship 0.2.1` installed from `elcoosp/ship`). Build env
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` throughout. The 9.9 GB disk
ceiling killed the gates runner TWICE (G2's link phase on the first
attempt, then G3's linker `ld … signal 7 [Bus error]` at 100% on the
fourth — the runner's G0/G1/G2 had already passed in that process); the
documented prune-between-phases mitigation was applied (test executables,
`registry/src`, incremental, doc artifacts; the nightly + 1.90 toolchains
uninstalled for the G2/G3 window, reinstalled for G7/G8) and every phase
ran the EXACT runner command.

- **G0** `cargo fmt --all --check` exit 0.
- **G1** clippy `--workspace --all-targets --all-features -- -D warnings
  -W clippy::pedantic` exit 0, zero warnings (the diff touches no Rust
  code).
- **G2** `cargo test --workspace --all-features` exit 0 — 334 `test
  result: ok` lines, 0 FAILED (the `hm122_pins` 101 on the third attempt
  was the ENOSPC ceiling during execution; 5/5 green in isolation).
- **G3** `cargo test --workspace --benches` exit 0 — 44 `test result: ok`,
  0 FAILED.
- **G4** `cargo deny check licenses bans` exit 0 ("bans ok, licenses ok").
- **G5** `cargo test --workspace --all-features r0` exit 0 — 299 `test
  result: ok`, 0 FAILED.
- **G6** `cargo doc --workspace --no-deps` (RUSTDOCFLAGS=-D warnings)
  exit 0, 42 crates.
- **G7** `cargo +1.90 check --workspace --all-targets` exit 0 (1m 59s,
  zero errors; three 1.90-only lint warnings on pre-existing test files —
  `hbr-test/tests/hm93_pins.rs`, `hbr-compile/tests/hm61_pins.rs`,
  `hbr-cli/tests/hm102_pins.rs` — none from this session's docs-only diff).
- **G8** `cargo xtask api-gate` exit 0 — "freshness: fresh", the semver
  leg reports the v0.9-baseline note (no release tag exists yet).
- `cargo xtask docs-check` exit 0 (129 milestones, 129 index rows,
  architecture v2 true).
- allow/expect grep over `crates/ xtask/src xtask/tests` = 0 hits.

Prefix proofs (unchanged honest refusals): `cargo xtask corpus validate`
exit 0 (14 entries, corpus-manifest-v1); `cargo xtask oracle refresh`
exit 2 (`"refused": true`, `captures_written: []`); `cargo xtask oracle
diff --json` exit 1 (typed `HBR-1005` over zero captures). Examples run:
`cargo run -p xtask --example settings_oracle` exit 0 (`"parity": true`,
1 tuple); `cargo run -p xtask --example argv_oracle` exit 0
(`"conformance": true`, 1 tuple, 1 TU).

## Explicitly left undone (next milestones)

- The board still has NO Linux-writable row (re-verified this session:
  the sixteen partial open halves are all runner-side); C.2 forbids
  inventing one. The eligible moves stay the session-121 handoff's (i)–
  (iii); (i) and (iii) are now landed, (ii) waits on a human ADR.
- The four repaired lanes (oracle capture steps, argv-oracle capture
  steps, the t4 digest step, the BSP session) still await their first
  post-repair scheduled run; HM-39/40's captures then need the human
  commit of `tools/oracle/captures/` + `tools/argv-oracle/captures/`.
- Runner capacity for macOS arm64 stays GitHub-side (three verbatim
  not-acquired refusals now scoreboard-visible); a label change is a
  plan-level decision (HM-33 A2).
- The G8 api-gate's freshness leg needs `cargo-public-api` + nightly on
  the CI image (the G8 workflow installs both); snapshots are fresh as of
  this session.
- The corpus provenance pin guard stands: any future re-pin MUST re-run
  `the_checked_in_manifest_pins_the_real_swiftpm_sample`.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow; this session's
sandbox installed rustup 1.99.1 + nightly + 1.90 + cargo-public-api +
cargo-deny + ship 0.2.1 from scratch (the image recycled).
2. Read this block, then the PR body's Drift section (the G8 gap: a
   public-API addition shipped without a snapshot regeneration while G8
   was NOT-RUN — the next public-API change must regenerate and review the
   diff item-by-item).
3. The eligible moves: (i) fold the NEXT nightlies' public evidence (the
   first post-repair runs — macos-corpus ≥ `25d73a40`, linux-ship-t4 ≥
   `cf0a5a56`) into the scoreboard; (ii) a human ADR naming the pool
   dispatch loop / push-based liveness (C.8); (iii) G8/G4/G7 run
   in-session from here on — only G8's CI image needs its tooling.
4. The 9.9 GB disk ceiling is the session's real constraint: the gates
   runner cannot complete G2→G3 in one process here; apply the documented
   prune between phases (test executables, registry/src, incremental;
   uninstall nightly/1.90 for the G2/G3 window, reinstall for G7/G8) and
   run each phase with the exact runner command.
5. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
   this file. Zip = full tracked tree + explicit untracked enumeration
   (never `git ls-files --others --exclude-standard` alone).

## Session one hundred twenty-one (2026-12-22)

> Session one hundred twenty-one summary: **the inherited session-114
> brief was STALE at the frontier (`30a411be`, six sessions ahead of the
> brief's `185fb98`), and the session's first move was the recon the
> brief capped: all five facts re-verified against the tree, not the
> logs — the brief's pinned M1/M2/M3 are DONE.** Fact (a): the macos.yml
> settings-oracle refresh/diff, argv-oracle refresh/diff and BSP steps
> carry `if: ${{ !cancelled() }}` (uploads `if: always()`), sit after
> the T3 tier / R0 corpus run / compatibility-scoreboard steps, and tee
> into the `hbr-lane-*.log` diagnostics the failure-diagnostics step
> tails. Fact (b): the linux-ship-t4 digest step computes
> `HBR_SDK_ROOT="$(xcrun --sdk iphoneos --show-sdk-path)"` by command
> substitution and exports it — the env-literal defect is gone. Fact
> (c): the four "missing" T3 bodies exist (`crates/hbr-casproxy/tests/
> hm62_t3.rs` A2/A3, `crates/hbr-sign/tests/hm80_pins.rs` codesign
> oracles, `crates/hbr-dist/tests/hm86_pins.rs` A2/A3,
> `crates/hbr-compile/tests/hm61_pins.rs` A4). Fact (d): the T3 tier
> runs `--features xtask/corpus,hbr-link/corpus,hbr-compile/corpus,
> hbr-bsp/corpus,hbr-xcodegen/xcodegen-t3,hbr-casproxy/corpus,
> hbr-sign/corpus,hbr-dist/corpus`. C.2 therefore moved the pick off
> the stale rows to the session-120 handoff's queued FIRST item — the
> corpus provenance pin (HM-33 A2's manifest noun). **M1 = the
> provenance repair, RED-first:** RED captured
> (`xtask/tests/corpus.rs::the_checked_in_manifest_pins_the_real_
> swiftpm_sample` exit 101: `646668d1… != b2104409…`); the root cause
> verified in git, not logs — c033f823's bump pinned `646668d1`
> (verified: touched only `tools/worker-image/README.md`) while the
> REAL last-touching commit of `examples/hello-macos` is `b2104409`
> (2026-12-19 "feat: docs site engine", which touched the fixture's
> four files — Package.swift, Hello.swift, carrot.txt, hobereau.toml);
> GREEN: the manifest re-pinned to `b2104409f…` with the
> renovate-style bump comment, 6/6 corpus pins +
> `cargo xtask corpus validate` (14 entries) exit 0. **M2 = C.9
> stop-and-report:** no eligible row exists — the fifteen hardware-
> gated partial remainders re-verified unchanged (the HM-42/55/110/127
> progress-log tails re-read: every open pin is a T3/T4
> xcodebuild/runner noun), the pool dispatch loop is named by NO ADR
> (`grep -rln 'dispatch|heartbeat|liveness' docs/adr/` empty),
> push-based liveness is unpinned scope — reported, never invented
> (C.2/C.9). Statuses unchanged wherever they were; HM-33 stays `done`
> (a repair, not a re-scope; the C.1.7 line is appended).

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 minimal, `rust-toolchain.toml` pinned
1.99.1 untouched; `ship` 0.2.1 installed from `elcoosp/ship`). Build
env `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` throughout; the
disk ceiling (9.9 GB, hit at 93% after the first G2) was handled with
the documented mitigation — the test executables pruned between gate
phases.

**RED→GREEN (M1):** `cargo test -p xtask --test corpus
the_checked_in_manifest_pins_the_real_swiftpm_sample` — RED exit 101,
`assertion left == right failed … 646668d1… != b2104409…` (captured in
the session log before any edit); after the manifest re-pin, GREEN —
`cargo test -p xtask --test corpus` 6/6 ok (all HM-33 pins,
exit 0), `cargo xtask corpus validate` exit 0 (14 entries,
corpus-manifest-v1). Prefix proofs (unchanged honest refusals):
`cargo xtask oracle refresh` exit 2 (`"refused": true`,
`captures_written: []` — never a vacuous capture without xcodebuild);
`cargo xtask oracle diff --json` exit 1 (typed `HBR-1005` over zero
captures). Examples run: `cargo run -p xtask --example settings_oracle`
exit 0 (`parity: true`, 1 tuple), `cargo run -p xtask --example
argv_oracle` exit 0 (`conformance: true`, 1 tuple).

**`cargo xtask gates` (first pass):** G0 `cargo fmt --all --check`
exit 0; G1 clippy
`--workspace --all-targets --all-features -- -D warnings -W
clippy::pedantic` exit 0, zero warnings (no fixes needed — the diff
touches no Rust code); G2 exit 0 — 334 `test result: ok` lines, zero
FAILED (the corpus-pin repair landed; the session-120 failed binary is
green); G3 exit 0 — 44 `test result: ok` lines, zero FAILED. The
runner then stopped at G4 exit 101 with the typed tooling-absent
refusal (`error: no such command: deny` — the session-119/120 NOT-RUN
state); **this session installed `cargo-deny`** and re-ran: G4 exit 0
(`deny check licenses bans` — the first in-session G4 since session
118; only duplicate-crate advisories), G5 exit 0 — 299 `test result:
ok` lines (`r0`), G6 exit 0 (docs, `RUSTDOCFLAGS=-D warnings`). The
runner's G7 leg died at the 1.90 toolchain install on the ceiling
(os-error-28) — **the documented prune (test executables + docs
artifacts) freed the disk, the 1.90 minimal toolchain installed, and
`cargo +1.90 check --workspace --all-targets` finished green in
1m 57s, zero errors — the first in-session G7 since session 118.**
G8 api-gate NOT-RUN (nightly + cargo-public-api
do not fit beside the two toolchains' target trees; the committed
snapshots are untouched — no public API changed, the diff touches no
Rust code). `cargo xtask docs-check` exit 0 (129/129).
allow/expect grep over `crates/ xtask/src xtask/tests` = 0 hits (no
new allows; the diff touches no Rust code at all).

## Explicitly left undone (next milestones)

- HM-129 stays `partial` on A4's T4 execution only (the Tart/Packer
  image build + probe equality on the `worker-image.yml` lane).
- The fifteen hardware-gated partial remainders stay blocked-external
  (unchanged); HM-39/40's captures still need the runner-side refresh
  + the human commit of `tools/oracle/captures/` +
  `tools/argv-oracle/captures/` (the lane is reachable — session 119's
  run-13 evidence).
- The pool follow-ups stay future work: push-based liveness/heartbeat
  is unpinned scope (a row or an ADR must name it first); the dispatch
  loop only if an ADR names it (C.8 — the grep is empty this session).
- The corpus provenance pin clobbered once already (c033f823 shipped a
  wrong pin); any future re-pin MUST re-run
  `the_checked_in_manifest_pins_the_real_swiftpm_sample` — the test is
  the guard.
- The G8 api-gate stays CI-owned (nightly + cargo-public-api do not
  fit beside the two toolchains' target trees); G7 is in-session
  green as of this session.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-33.md` (the session-121 line) and the PR
body's Drift section.
2. The board has NO Linux-writable row left (verified this session):
C.2 forbids inventing one. The eligible moves are (i) the hardware
lanes' public evidence (fold the nightly runs' diagnostics into the
scoreboard), (ii) an ADR merged by a human to name the pool dispatch
loop / push-based liveness (C.8), (iii) the G8 api-gate tooling
(nightly + cargo-public-api) where the disk allows.
3. `cargo-deny` and the 1.90 MSRV toolchain are installed in the
session sandbox image now — G4 and G7 should run in-session from here
on; only G8 needs its tooling where the disk allows.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).


## Session one hundred twenty (2026-12-22)

> Session one hundred twenty summary: **HM-129's pool management — the
> row's Scope noun ("Reference worker agent and pool management for
> macOS builds at scale"), proven ABSENT before the pick (`decide` had
> no production consumer: the autoscaler decided, nothing acted) —
> landed RED-first.** `crates/hbr-remote/src/pool.rs`:
> `PoolManager::reconcile` (one tick: reap dead workers via the bounded
> `try_wait`, compute the REAL autoscaler's `decide` over the observed
> pool state, act) — grow starts the REAL `hobereau-worker` serve
> process through the sanctioned `hbr_exec::spawn_streaming` seam from
> the provisioned `worker-enrollment-record-v1` record (the bounded
> readiness-or-death poll), the readiness advertisement parsed
> fail-closed and VERIFIED against the decision (the pool counts what
> the worker reports, never what the record promised); shrink retires
> the newest idle workers of the fingerprint (the pure
> `retirement_victims` selection) through
> `hbr_exec::kill_process_group` + wait (HM-56); `drain`/Drop reap
> everything (the leak contract at the pool level). `HBR-1922`/
> `HBR-1923` appended (codegen 567 constants), typed
> `RemoteError::PoolStart`/`PoolRetire`; the missing-root refusal
> rides `HBR-1919`. Pins 4/4 (`crates/hbr-remote/tests/hm129_pool.rs`,
> the Scope line verbatim) + 2 T1 units; RED captured (E0432 unresolved
> `hbr_remote::pool`, exit 101). Example + `docs/worker.md` extended in
> the same vertical slice. Frontier drift: the inherited session-114-era
> instructions pinned M1/M2/M3 = HM-39/HM-40 capture-lane reachability
> + HM-61 A4 — sessions 115-119 landed exactly those (verified in the
> files: the macos.yml oracle/argv/BSP steps carry
> `if: ${{ !cancelled() }}` + tee'd `hbr-lane-*.log` diagnostics +
> `if: always()` uploads; the T3 tier carries the
> hbr-casproxy/hbr-sign/hbr-dist corpus features; the HM-61/62/80/86
> `#[ignore]` bodies exist; the linux-ship-t4 digest step computes
> `HBR_SDK_ROOT` by command substitution). The pick moved to the
> handoff's next row (HM-129's remaining Scope noun) per C.2. Gate
> state: G0/G1 exit 0 via `cargo xtask gates`; G2 332 `test result: ok`
> lines with exactly TWO failed binaries, both diagnosed — the corpus
> provenance pin (UPSTREAM-OWNED drift: the sample's real last-touching
> commit is `b2104409` while the manifest pinned `646668d1`; queued as
> the next session's FIRST item — session 121 repaired it) and the
> docs_site staleness (fixed by `cargo xtask docs-site generate`, rerun
> green 7/7); G3 44 ok lines; G5 299 ok lines; G6 zero warnings; G4/G7/
> G8 NOT-RUN (tooling/disk); `docs-check` 129/129; `ga-check` exit 0
> (9 gates, 0 unmet, 30 matrix rows); diag drift tests green (codegen
> 567 constants idempotent). Linux prefix proofs: `corpus validate` ok
> (14 entries), `oracle refresh` refuses honestly (exit 2,
> `captures_written: []`), `oracle diff --json` refuses over zero
> captures (exit 1, typed `HBR-1005`). Disk ceiling hit four times,
> recovered every time. Left undone: HM-129 partial on A4's T4
> execution only; the corpus-pin drift (FIRST queue item); the dispatch
> loop future work; fifteen hardware-gated rows unchanged; HM-39/40's
> captures need the runner-side refresh + human commit.

## Session one hundred nineteen (2026-12-22)

> Session one hundred nineteen summary: **HM-129's worker PROGRAM — the
> row's Scope noun `hobereau-worker`, proven ABSENT before the pick
> (no `[[bin]]` target anywhere; `hbr-remote` was lib-only) — landed,
> RED-first, and the DoD's `docs/` entry landed in the same vertical
> slice because the user-facing surface it waited for now exists.**
> The recon was bounded: the session-118 handoff named the candidates;
> the pick re-verified the row (slices a-d logged, sessions 108/109/111;
> the Scope's `hobereau-worker` had no binary), so the pick was the
> program. M1: `crates/hbr-remote/src/bin/hobereau_worker.rs` (the
> `hobereau-worker` [[bin]]) over the new
> `crates/hbr-remote/src/worker_serve.rs` — `enroll_from_record` (the
> fail-closed `worker-enrollment-record-v1` replay path: only the two
> advertisement wire constants, the toolchain fingerprint required,
> `HBR-1917` on every untrusted shape — the `DeclaredFingerprint::
> parse` discipline), `startup_document` (`worker-serve-v1`) and
> `execution_document` (`worker-execution-v1`). The binary enrolls
> (record replay, or the live probe — a probe-less host refuses typed,
> never a guessed fingerprint), fronts the REAL CAS lane over the real
> tonic transport BEFORE advertising (an advertisement naming an
> unreachable lane is not honest), refuses a missing pool root
> (`HBR-1919` — operator provisioning), then serves (one JSON line
> flushed before the park, mirrored into `--readiness`) or executes
> ONE action through the REAL `WorkerSandbox` edge and reports. Pins
> 3/3 (`crates/hbr-remote/tests/hm129_worker_bin.rs`, A1/A2 verbatim),
> RED captured (3/3 FAILED at the absent `CARGO_BIN_EXE_hobereau-
> worker`); every pin spawns the REAL binary through the sanctioned
> `hbr_exec::spawn_streaming` seam over the REAL `MockReapiServer`
> transport: the mismatch refuses `HBR-1916` with an EMPTY pool root,
> the serve document carries exactly the sorted advertisement (stdout
> and the readiness file agree), the exec runs end-to-end (the
> output's digest fetches the exact bytes through the same lane) and
> the pool root is empty afterwards. No new diagnostic codes (the
> existing `HBR-1916/1917/1919` vocabulary; registry untouched).
> `docs/worker.md` (enroll, serve/exec, the pool root, the T4 image
> path) closes the session-111 deferral. Micro-debt cleaned: the
> session-118 queue's stale body Status rows — HM-102 and HM-106
> carried `| Status | todo |` under front matter `partial`; both now
> mirror (HM-86 verified already correct). **REAL drift surfaced by
> the gates and repaired:** the corpus provenance pin — session 111's
> `646668d` touched `examples/hello-macos` (the worker-image recipe's
> uploaded files) without the renovate-style manifest bump, so
> `the_checked_in_manifest_pins_the_real_swiftpm_sample`
> (`xtask/tests/corpus.rs` A2) was red at the frontier; the pin was
> bumped to the last-touching commit the test itself enforces
> (C.8: repaired and reported, never silently edited — this block and
> the PR body's drift section carry it). The fact-(e) fold-in (five
> sessions API-rate-limited) landed via the actions pages' embedded
> JSON, which is not API-rate-limited: `macos-corpus` 13/13 red with
> the biphasic duration pattern (six fast capacity-refusal-class
> fails; seven real executions); run 12 (Dec 21, head `82153fe`)
> carries the refusal verbatim ("The job was not acquired by Runner of
> type hosted even after multiple attempts"); run 13 (today, head
> `185fb98`) EXECUTED — one exit-101 step and all three capture/corpus
> artifact uploads RAN and found no files, confirming the
> session-115/116 reachability repair is live and that HM-39/40's
> captures still await the macOS human commit; `linux-ship-t4` 6/6
> red, post-repair runs 5/6 (`82153fe`/`caeb543`) still exit-101, the
> step-level summaries stay API-gated. Status stays `partial` (C.7 —
> A4's T4 image execution is the hardware lane's). ROADMAP.md
> untouched; no ratchet seeding; no runner-label change.

## Gate state (verified this session)

Bare sandbox (rustup 1.99.1 minimal reinstalled; `rust-toolchain.toml`
pinned 1.99.1 untouched). **G0 `cargo fmt --all --check` exit 0** (one
en-route normalization of the new files). **G1 `cargo clippy
--workspace --all-targets --all-features -- -D warnings -W
clippy::pedantic` exit 0, zero warnings** (fixes en route, all in the
new code: `map_clone`/`map_unwrap_or` in the argv helper, two
`single_match_else` to `if let`, one `items_after_statements` (the
`io::Write` import hoisted), one `collapsible_if` collapsed to a
let-chain (edition 2024), one `used_underscore_binding` in the pins'
scratch helper). allow/expect grep over `crates/ xtask/src xtask/tests`
= 0 hits (no allows; the workspace's two documented lint relaxations in
`[workspace.lints]` are the only ones). **G2 `cargo test --workspace
--all-features`: 280 `test result: ok` lines across the workspace,
1 FAILED suite — the corpus provenance pin against session
111's stale manifest (REAL drift, see the summary; repaired by the
renovate-style pin bump the test itself enforces). The repaired state
reran green: `cargo test -p xtask --all-features --test corpus` exit 0
(6 passed, 1 ignored) and `cargo test -p xtask --all-features` exit 0
(27 ok lines). The 9.9 GB disk hit 100% twice en route (the
documented os-error-28 mode); the failing-suite leg and G3 were rerun
after pruning the test executables.** **G3 `cargo test --workspace
--benches` exit 0 on the rerun — 44 `test result: ok` lines, zero
FAILED** (the first pass died at the `hbr-bundle` bench root creation
on StorageFull — environmental). `cargo xtask docs-check` exit 0 (129
milestones, 129 index rows). `cargo xtask corpus validate` exit 0 (14
entries, corpus-manifest-v1). The oracle honesty refusals: `oracle
refresh` exit 2 (`"refused": true`), `oracle diff --json` exit 1
(`HBR-1005` over zero captures), `argv-oracle refresh` exit 2
(`"refused": true`), `argv-oracle diff --json` exit 1 (`HBR-1005`) —
never vacuous-pass. Build env: `CARGO_INCREMENTAL=0
CARGO_PROFILE_TEST_DEBUG=0`. G4 `cargo deny` NOT-RUN (tooling absent;
NO dependency additions this session — `serde_json` was already a
direct dependency of `hbr-remote`, the lock is untouched). G6/G7/G8
NOT-RUN (the sandbox disk ceiling; no published crate's public API
changed — `worker_serve` is a new module behind the existing crate, the
registry snapshots untouched).

## Explicitly left undone (next milestones)

- HM-129 stays `partial` on A4's T4 execution only: the Tart/Packer
  image build and the probe equality over the REAL worker image (the
  `worker-image.yml` lane). Everything T2-provable is green.
- HM-39/40's captures: the lane reachability is confirmed live (run
  13's uploads executed); the captures need a successful runner-side
  `oracle refresh` and the human commit of `tools/oracle/captures/` +
  `tools/argv-oracle/captures/`.
- HM-62's remaining noun: the real `xcodebuild` exchange over the
  daemon's socket (T3 macOS) + the `SetSession` confirmation (the T3
  recording decides).
- The step-level lane diagnostics (csreq DR parity, pkgutil exit
  semantics, `HBR_TSA_URL`) stay unfixed-in-docs until a job-page/API
  read is possible — the run-level evidence is in this block and the
  PR body.
- The worker program's real-pool dispatch loop (bot management) is
  future work; the recorded pull contract (`--exec`) is the landed
  surface.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_TEST_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-129.md` (slice e's entry), then
`crates/hbr-remote/src/worker_serve.rs` (the honesty boundaries are
the T4 lane's contract).
2. Re-verify G6/G7 where the disk allows; rerun G2 before trusting it
stale (this session's G2 carried the corpus-pin drift — the bump is
in the tree now).
3. The next Linux-writable block: the board has no `todo` row and
every partial's remainder is hardware/lane — the queue is (a) the
HM-39/40 human-commit loop when the macOS lane lands artifacts, (b)
the worker program's dispatch loop only if an ADR names it, (c) the
report-only drift (runner-capacity counting, the lane-diagnostics
fold-in when readable).
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).

## Session one hundred eighteen (2026-12-22)

> Session one hundred eighteen summary: **HM-62's daemon slice — the LLVM
> `RemoteCacheProto` gRPC daemon over a REAL Unix domain socket — landed,
> RED-first at both seams, after the handoff's "next milestone" pointer
> was proven stale.** The recon was bounded: the session-116/117
> "next milestones" queue named "HM-129 slices b/c" as the next
> Linux-writable block, but the HM-129 progress log + the tree prove
> slices b/c LANDED in session 109 (`crates/hbr-remote/src/{sandbox,
> autoscaler}.rs`, `tests/hm129_slice_{b,c}.rs` exist; A1–A4 all have
> their T2 halves; the row's remainder is A4's T4 execution — Tart/
> Packer macOS host only). The pointer had been copied forward between
> handoffs — drift, reported not edited (C.8). The pick moved to the
> queue's other named remainder: "the LLVM gRPC Unix-socket daemon slice
> (HM-62's remaining noun)". M1: `crates/hbr-casproxy/src/
> remote_cache.rs` — the REAL tonic server over a REAL Unix socket
> speaking the REAL protos' wire schema (fetched this session from the
> `Timing-GmbH/CASBuildCache` mirror of LLVM's `compilation_caching_
> {kv,cas}.proto` — package `compilation_cache_service.{keyvalue,cas}.
> v1`, field numbers included, LLVM license header attributed; the
> GitHub API stayed rate-limited, the raw fetches did not), every route
> lowering into the SAME real `Casproxy::handle` over the SAME real
> store; the real tonic client (`tower service_fn` UDS connector +
> `TokioIo`) drives it — 3 pins green in `crates/hbr-casproxy/tests/
> hm62_daemon.rs` (A2 verbatim + ADR-0024 §"Decision" 3 verbatim), RED
> captured (`E0432 unresolved import hbr_casproxy::remote_cache`). M2:
> `hobereau cas serve --socket` (`casproxy-serve-v1` startup doc,
> flushed before the park) — pinned RED-first in `crates/hbr-cli/tests/
> hm62_pins.rs` (the REAL binary through the sanctioned `hbr_exec`
> `spawn_streaming` seam: socket poll, wire round-trip, group kill, doc
> asserted post-reap; RED: "the daemon binds its socket"). The example
> extended; status `partial` (C.7 — A2/A3's first REAL acceptance run is
> the lane's); zero plan-prose edits; no ratchet seeding; no runner-
> label change; ROADMAP.md untouched. Honesty boundaries documented in
> the module docs: the xcodebuild exchange stays T3 macOS; the served
> protos carry no version field (A1's version clause stays the
> recorded-frame contract); `SetSession` is not in the served protos.
> The GitHub Actions API read (fact (e)) stayed rate-limited — no
> public-run fold-in (fourth session).

## Gate state (verified this session)

Bare sandbox (rustup 1.99.1 minimal reinstalled; `ship` installed from
`elcoosp/ship --locked`). **G0 `cargo fmt --all --check` exit 0** (the
new daemon code rustfmt-normalized en route). **G1 `cargo clippy
--workspace --all-targets --all-features -- -D warnings -W
clippy::pedantic` exit 0, zero warnings** (fixes en route:
`format_collect` → fold in the hex helper, `needless_pass_by_value` on
the route handlers, `needless_borrow`, `unnecessary_wraps`,
`match_bool`, a `similar_names` in the example). allow/expect grep over
`crates/ xtask/src xtask/tests examples benches` = 0 hits. G2/G3 ran
chunked per workspace member with test-executable pruning between
chunks (the 9.9 GB disk at 78% after the clippy build — the
session-114..117 os-error-28 discipline, see
`/home/z/my-project/scripts/gate_chunks.sh`; per-member logs under
`/tmp/g2-*.log`, `/tmp/g3-*.log`). The docs-check, corpus validate and
the oracle refusals ran after the chunked gates landed. **G2 chunked
exit 0 across ALL 35 members — 331 `test result: ok` lines, zero
FAILED** (the 9.9 GB disk hit 100% twice en route — the documented
os-error-28 / `ld signal 7` mode; hbr-mcp +5, xtask +22, hbr-cli +26 ok
lines on the pruned reruns; per-member logs `/tmp/g2-*.log`, rerun logs
`/tmp/g2-*-rerun.log` / `/tmp/g2-*-final*.log`). Two REAL staleness
failures surfaced en route and were regenerated (the `cas serve`
surface churned them; the pins caught it exactly as designed): the
HM-116 bash-completion golden and the docs-site `cli.md` page. **G3
`cargo test --workspace --benches` chunked exit 0 — 35/35 members, 43
ok lines.** `cargo xtask docs-check` exit 0 (129 milestones, 129 index
rows). `cargo xtask corpus validate` exit 0 (14 entries). The oracle
refusals stay honest: `oracle refresh` / `argv-oracle refresh` exit 2
(`refused: true`), `oracle diff --json` / `argv-oracle diff --json`
exit 1 (`HBR-1005` over zero captures) — never vacuous-pass. G4 `cargo deny` NOT-RUN (tooling absent; two workspace-internal
dep edges added — `tower`/`hyper-util` into hbr-casproxy — both ALREADY
in the lock as tonic's direct dependencies, no version churn). G6/G7
stale verdicts from session 117: rerun where the disk allows — NOT-RUN
this session (the disk could not hold the doc tree + the 1.90
toolchain; no published crate's public API changed).

## Explicitly left undone (next milestones)

- The REPORT-ONLY queue is unchanged: the runner-capacity drift (count
  refusals separately from real reds), the stale HM-102/HM-106 body
  Status rows ("todo" vs front matter `partial`), HM-86's stale body
  Status row, the session-116/117 "HM-129 slices b/c" pointer drift
  (this file's own stale line — the block above supersedes it).
- HM-62's remaining noun: the real `xcodebuild` exchange over the
  daemon's socket (the T3 macOS corpus lane) + the `SetSession` session
  proto confirmation (the fixtures' frame remains the recorded
  contract) + the reference-echo `Value` keying (the daemon serves the
  single empty-keyed entry; the T3 recording decides the real keying).
- HM-39/HM-40 captures still need the human-commit loop (artifacts →
  stamps verified → `tools/oracle/captures/` + `tools/argv-oracle/
  captures/`).
- Micro-debt cleaned (the additive CLI surface churned two generated
  artifacts; both regenerated by their pinned mechanisms):
  `crates/hbr-cli/tests/golden/hm116_complete_bash_v1.sh` (the HM-116
  golden, `HBR_UPDATE_GOLDENS=1` bless) and
  `docs/site/src/reference/cli.md` (`cargo xtask docs-site generate`).
- The first-night lane diagnostics to fold in (unchanged from session
  117): csreq DR parity, pkgutil exit semantics, the real-TSA lane's
  operator `HBR_TSA_URL`.
- The GitHub Actions API read (fact (e)) — fold the public
  `$GITHUB_STEP_SUMMARY` diagnostics into the board next session.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_TEST_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-62.md`'s slice-d line, then the daemon's
honesty boundaries in `crates/hbr-casproxy/src/remote_cache.rs` (they
are the T3 lane's contract).
2. First: re-verify G6/G7 where the disk allows; rerun G2 before
trusting it stale.
3. Then the next Linux-writable block. HM-129's slices are ALL landed
(a: session 108; b+c: session 109; d: session 111) — its remainder is
A4's T4 execution only (hardware-gated). Candidates: the `docs/`
user-visible entry the farm's DoD still names, or the next open row's
T3-body/lane work per the queue.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
and this file. Zip = full tracked tree + explicit untracked
enumeration (never `git ls-files --others --exclude-standard` alone).

> Session one hundred seventeen summary: **the last two missing-T3-body
> drifts closed — HM-80's codesign-oracle bodies and HM-86's pkg/dmg
> bodies — both pinned RED-first (absent-body proof `--list --ignored`
> = 0 tests BEFORE anything landed, plus lane pins captured RED on the
> pre-repair YAML), and the T3-tier feature expansion (session-115
> fact (d)) delivered by the same join.** The recon was bounded to the
> handoff's pointer: the frontier had ADVANCED past the session-115
> brief (sessions 115/116 landed HM-39/HM-40 lane reachability, the
> HM-61 A4 body, HM-62's A2/A3 bodies and the HM-102/HM-106 repairs),
> so the pick moved to the session-116 "next milestones" queue —
> `milestones/HM-80.md` and `milestones/HM-86.md` fully. M1 (HM-80):
> three `#[cfg(feature = "corpus")] #[ignore]` bodies in
> `crates/hbr-sign/tests/hm80_pins.rs` — `a1_t3_codesign_verify_strict_
> accepts_the_pkcs12_identity_seal` (A1 T3: the openssl-produced PKCS#12
> identity seals the real fixture image, the REAL `codesign --verify
> --strict` accepts through the sanctioned `hbr_exec::RealDriver` seam,
> honest SKIP without host codesign), `a3_t3_recorded_codesign_
> designated_requirement_parity` (A3 T3: the REAL `csreq -b` records
> the requirement blob live and it compares byte-for-byte against the
> compiled `RequirementExpression::blob()`'s requirement bytes for BOTH
> standard templates — Developer ID `…1.13`, Apple Distribution `…1.4.1`;
> probe distinguishes "csreq absent" from "refused a valid requirement"),
> `t3_real_tsa_network_lane_stamps_the_cms` (the RFC 3161 edge over REAL
> network `curl` inside the `TimestampTransport` closure — the
> caller-owned transport type — the signer validating PKIStatus +
> imprint before the token rides; honest SKIP without the
> operator-provided `HBR_TSA_URL`, never faked). M2 (HM-86): two
> `#[cfg(feature = "corpus")] #[ignore]` bodies in
> `crates/hbr-dist/tests/hm86_pins.rs` — `a2_t3_pkgutil_check_signature_
> and_installer_accept_the_rust_pkg` (the T2-pinned build+sign path
> feeds the REAL `pkgutil --check-signature` and REAL `installer
> -target CurrentUserHomeDirectory`, stdout/stderr in every assertion
> message) and `a3_t3_hdiutil_mounted_image_tree_digest_verifies` (real
> `DmgDelegate`/`hdiutil create` → `record_dmg_digest` → `hdiutil
> attach -nobrowse -readonly -mountpoint` → `verify_dmg_digest` over the
> MOUNTED tree → `hdiutil detach`). The lane half for both: `xtask/
> tests/lane_wiring.rs` pins `hm80_t3_codesign_oracle_bodies_ride_the_
> macos_corpus_lane` + `hm86_a2_a3_t3_pkg_and_dmg_bodies_ride_the_macos_
> corpus_lane` (tier feature + verbatim pin quotes + body functions;
> both RED captured) → `.github/workflows/macos.yml`'s T3 tier now
> carries `hbr-sign/corpus,hbr-dist/corpus` (the HM-33-pinned substring
> intact) — which also reaches the EXISTING hm78/hm82/hm85 corpus
> bodies for the first time (M3, the queued expansion). The per-crate
> corpus comments state the tier's real T3 shape (the session-116 doc
> rule). Linux prefix proof: `corpus validate` exit 0 (14 entries);
> `oracle refresh` / `argv-oracle refresh` refuse honestly (exit 2,
> `refused: true`); `oracle diff --json` / `argv-oracle diff --json`
> refuse over zero captures (exit 1, `HBR-1005`) — never vacuous-pass;
> examples `settings_oracle` / `argv_oracle` run green. Zero status
> flips (C.7), zero plan-prose edits (C.8: HM-86's "no macOS host here"
> Status row stays — the progress-log line supersedes it). FORBIDDEN
> list held: no ratchet seeding, no runner-label change (the runner-
> capacity refusals stay REPORTED drift), no ROADMAP.md edit. The
> GitHub Actions API stayed rate-limited (third session) — no public-
> run read; the static evidence stands alone.

## Gate state (verified this session)

Build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0`, chunked per
workspace member with test-executable pruning between chunks (the
9.9 GB disk again: the first G3 pass died os-error-28 at `hbr-fs` —
the session-114/115/116 failure mode — and the resumed pass went
green after the aggressive prune). **G0 `cargo fmt --all --check` exit
0** (rustfmt normalized the new test code first). **G1 `cargo clippy
--workspace --all-targets --all-features -- -D warnings -W
clippy::pedantic` chunked exit 0, zero warnings** (first pass aborted
at `hbr-sign` on three `doc_markdown` errors in the new bodies —
`RustCrypto`/`CodeDirectory`/`PKIStatus` backticks — fixed at the root
and every member re-checked green). **G2 `cargo test --workspace
--all-features` chunked exit 0 — 331 `test result: ok` lines, zero
FAILED.** **G3 `cargo test --workspace --benches` chunked exit 0**
(the resumed pass covered every member). allow/expect grep over
`crates/ xtask/src xtask/tests examples bench` (the robust ERE
`#\[(allow|expect)|#!\[(allow|expect)|cfg_attr\([^)]*_(allow|expect)`)
= 0 hits. `cargo xtask docs-check` exit 0 (129 milestones, 129 index
rows). `cargo xtask corpus validate` exit 0 (14 entries). G4 `cargo
deny` NOT-RUN (tooling absent; no external crates touched — the graph
is unchanged). G6 `RUSTDOCFLAGS="-D warnings" cargo doc` NOT-RUN (disk
ceiling; no public API changed). G7 `cargo +1.90 check` NOT-RUN (the
1.90 toolchain not installed; CI runs it). `ship validate` exit 0 over
the final ship.toml (9 commit groups, 9 paths). The GitHub Actions API
stayed rate-limited — no public-run read (third session running).

## Explicitly left undone (next milestones)

- HM-129 slices b/c — the next large Linux-writable block (unchanged
  from the session-116 queue).
- The REPORT-ONLY queue is otherwise unchanged: the runner-capacity
  drift (count refusals separately from real reds), the LLVM gRPC
  Unix-socket daemon slice (HM-62's remaining noun), the stale
  HM-102/HM-106 body Status rows ("todo" vs front matter `partial`).
- NEW stale-prose row (C.8, reported not edited): HM-86's body Status
  row still reads "no macOS host here" for the T3 halves — the
  session-117 progress-log line above supersedes it; the row's front
  matter stays `partial` because the first REAL acceptance run is the
  lane's.
- The first-night lane diagnostics to fold in: the csreq DR parity may
  red if Apple's framing differs from the compiled blob (both byte
  strings print); pkgutil's exit semantics over the self-signed chain
  and the home-dir install policy may need one assertion correction
  against the tool's real output; the real-TSA lane waits for an
  operator `HBR_TSA_URL`.
- The GitHub Actions API read (fact (e)) — fold the first public
  `$GITHUB_STEP_SUMMARY` diagnostics of the repaired lane into the
  board next session.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_TEST_DEBUG=0`. Unshallow the clone if shallow. Read this
block, then `milestones/HM-129.md` fully (slices b/c), and fold the
latest nightly macos-corpus run's public summary into the scoreboard
if the API allows.
2. First: finish G6/G7 where the disk allows (the stale verdicts from
   sessions 116/117).
3. Then HM-129 slices b/c TDD-first at their plan-assigned seams, RED
   captured before anything lands.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`,
   and this file. Zip = full tracked tree + explicit untracked
   enumeration (never `git ls-files --others --exclude-standard`
   alone).

## Session one hundred sixteen (2026-12-22)

> Session one hundred sixteen summary: **HM-62's missing A2/A3 T3 bodies
> landed (the handoff's designated next work) plus the two queued
> lane-reachability repairs — HM-106's BSP step and HM-102's
> linux-ship-t4 env-literal root cause — all pinned RED-first in
> `xtask/tests/lane_wiring.rs` and fixed over the real workflow files.**
> The recon was bounded to the handoff's pointer ("then
> `milestones/HM-62.md` fully"): the crate's `#[ignore]` grep was EMPTY
> while the Cargo.toml corpus comment claimed tests that did not exist —
> fact (c) of the handover, confirmed against the live tree
> (`cargo test -p hbr-casproxy --features corpus -- --list --ignored` =
> 0 tests crate-wide). M1 (HM-62): the corpus-feature T3 bodies
> `crates/hbr-casproxy/tests/hm62_t3.rs` —
> `a2_real_second_clean_build_reports_hits_served_by_the_proxy` +
> `a3_real_entries_cross_roots_measured_and_documented` (A2/A3 verbatim) —
> drive the REAL compiler per ADR-0023 (swift-frontend CAS flags over two
> checkout roots) through the REAL `hbr_exec::RealDriver` (HM-07 A1's
> sanctioned spawn seam — the first G2 pass CAUGHT the raw spawn via
> `a1_no_direct_process_spawns_outside_hbr_exec`; the bodies were rerouted
> and `hbr-exec` joined as a dev-dependency) into the REAL LLVM-protocol
> handler (`Casproxy::handle`) over the REAL `hbr-cas` store: build A runs
> cold (proxy miss), registers through the recorded frames
> (`SetSession`/`Save`/`Put`/`PutValue`), build B — a second CLEAN build —
> HITS through the proxy (GetValue found, Get byte-identical, the
> source-blob reference); A3 measures (root-invariant key derivation
> asserted, a variant key discriminates, bytes/entries/calls) and prints
> `casproxy-cross-root-measurement-v1` into the lane's captured T3 log.
> The remaining T3 noun — the real xcodebuild exchange over the LLVM gRPC
> Unix socket (ADR-0024 §3) — is NAMED as the daemon-slice remainder,
> never faked (C.7); the corpus comment rewritten to the honest shape.
> The macos.yml T3 tier now enables `hbr-casproxy/corpus` (the HM-33-pinned
> substring intact) — without it the bodies compile OUT; the lane_wiring
> pin asserts the tier AND the body file AND the verbatim pin quotes. M2
> (stretch, both landed): the `BSP session` step carried no `if:` and sat
> after the expected-red scoreboard (the HM-39/40 defect class, one step
> later) → `if: ${{ !cancelled() }}` (pin
> `hm106_t3_bsp_session_step_runs_whenever_the_job_is_not_cancelled`, RED
> captured); the macos-reference digest step set `HBR_SDK_ROOT: $(xcrun
> --sdk iphoneos --show-sdk-path)` as a STEP-LEVEL env — GitHub Actions
> never shell-expands env values, so the in-process test read the LITERAL
> string, the typed refusal fired, exit 101 (the 0/5 lane's root cause,
> provable statically) → the env block deleted, the run script computes
> and exports BOTH variables before `cargo test` (pin
> `hm102_a1_the_macos_reference_digest_step_expands_the_sdk_root_in_the_
> script`, RED captured). Linux prefix proof: `corpus validate` exit 0
> (14 entries); `oracle refresh` / `argv-oracle refresh` refuse honestly
> (exit 2, `refused: true`); `oracle diff --json` / `argv-oracle diff
> --json` refuse over zero captures (exit 1, `HBR-1005`) — never
> vacuous-pass. Zero status flips, zero plan-prose edits (C.8). The
> FORBIDDEN list held: no ratchet seeding, no runner-label change (the
> five runner-capacity refusals stay REPORTED drift), no ROADMAP.md edit.
> GitHub Actions API still rate-limited — no public-run read this session
> (third session running).

## Gate state (verified this session)

Bare sandbox (rustup 1.99.1 minimal installed; `ship` installed from
`elcoosp/ship --locked`). The 9.9 GB disk forced the chunked pattern
throughout: the one-shot G2 died os-error-28 at 100% twice (the
session-114/115 failure mode) and G3's one-shot died the same way; every
gate ran per workspace member with test-executable pruning between chunks
(`CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0`). **G0 `cargo fmt --all
--check` exit 0** (two rustfmt passes en route over the new test code).
**G1 `cargo clippy --workspace --all-targets --all-features -- -D warnings
-W clippy::pedantic` exit 0, zero warnings** (fixes en route:
`format_collect` in the T3 bodies' hex helper, `doc_markdown` on the
env-policy comment; the rerun after the HM-07 reroute also exit 0). **G2
chunked exit 0 — 332 `test result: ok` lines, 2423 tests passed, zero
FAILED** (the first xtask chunk failed ONE test —
`the_checked_in_manifest_pins_the_real_swiftpm_sample` — a SHALLOW-CLONE
artifact: `git log -1 -- examples/hello-macos` returned the graft-boundary
commit 06afe0d3 instead of the manifest's b2104409; `git fetch --unshallow`
fixed the derivation and the chunk rerun went green — the session-115
handoff's "unshallow the clone if shallow" note, honored). **G5 chunked
exit 0 — 295 ok lines.** G4 `cargo deny` NOT-RUN (tooling absent; one
workspace-internal dev-dependency edge added — `hbr-exec` into
hbr-casproxy's dev-deps — no external crates). **G3 `cargo test
--workspace --benches` chunked exit 0 — 43 ok lines** (the one-shot died
os-error-28; the per-member rerun went green, matching session 115's 43).
G6
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` NOT-RUN this
session (disk ceiling; the doc snapshots are untouched — no public API
changed). G7 `cargo +1.90 check` NOT-RUN (the 1.90 toolchain is not
installed and the disk could not hold it; CI runs it). G8 api-gate
NOT-RUN (no published crate's public API changed; `xtask` is not
snapshotted). `cargo xtask docs-check` / `ga-check`: NOT-RUN as one
command this session (the disk squeezed everything; xtask's own test
chunk — 22 ok lines, which builds the same tree the checks need — ran
green, `cargo xtask corpus validate` exit 0, and `ship validate` exit 0
over the final ship.toml — 10 commit groups, 10 paths, "Ready to ship").
allow/expect grep over
`crates/ xtask/src xtask/tests examples benches` = 0 hits (the task's
literal ERE `#!?[(allow|expect)(|cfg_attr([^)]*_allow(` is an invalid
POSIX ERE — "Unmatched ( or \\(" — the robust equivalent
`#\[(allow|expect)|#!\[(allow|expect)|cfg_attr\([^)]*_(allow|expect)` ran
instead). Build env: `CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0`.

## Explicitly left undone (next milestones)

- The REPORT-ONLY queue is unchanged plus nothing new: HM-80 T3 codesign
  oracles + HM-86 A2/A3 T3 bodies (grep `#[ignore` still empty there);
  the T3-tier feature expansion for the EXISTING hm78/hm82/hm85 bodies
  (`hbr-sign/corpus,hbr-dist/corpus` — keep the
  `xtask/tests/corpus.rs` substring intact); HM-129 slices b/c (the next
  large Linux-writable block); the runner-capacity drift (count refusals
  separately from real reds).
- HM-62's remaining noun: the LLVM gRPC Unix-socket daemon slice (the
  A2/A3 serving loop is proven over the real compiler/handler/store; the
  xcodebuild-over-socket exchange is named, not faked).
- HM-39/HM-40 captures still need the human-commit loop (artifacts →
  stamps verified → `tools/oracle/captures/` + `tools/argv-oracle/captures/`).
- Stale plan-prose (C.8, reported not edited): the HM-102/HM-106 body
  Status rows still read "todo" while front matter reads `partial`.
- The stale G6/G7 verdicts: rerun doc with `-D warnings` and the 1.90
  check where the disk allows.

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_TEST_DEBUG=0`. Unshallow the clone if shallow (this
session proved why: the HM-33 provenance pin compares `git log -1`
against the manifest). Read this block, then `milestones/HM-80.md` and
`milestones/HM-86.md` fully (the next Linux-writable T3 bodies), then the
T3-tier expansion in `.github/workflows/macos.yml` (substring intact).
2. First: finish G3 if the chunked run is stale, then G6/G7 where the
disk allows.
3. Then the HM-80 T3 body TDD-first (its plan-assigned crate's pins file,
`crates/hbr-sign/tests/`), RED captured before the body lands.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
this file. Zip = full tracked tree + explicit untracked enumeration
(never `git ls-files --others --exclude-standard` alone).

## Session one hundred fifteen (2026-12-22)

> Session one hundred fifteen summary: **TWO lane-mechanism milestones
> worked at the noun level (HM-39, HM-40 — the nightly capture steps
> were UNREACHABLE, now reachable-with-ratchet-bite) plus the missing
> HM-61 A4 T3 test body landed.** The recon was bounded (the task's
> ratchet-handoff terms; no 129-row re-audit — sessions 111-114 did
> that four times) and verified five facts, each against the real
> files: (a) `macos.yml`'s settings-oracle refresh + diff, argv-oracle
> refresh + diff and BSP-session steps carried NO `if:` condition and
> sat AFTER the compatibility scoreboard step whose first run over the
> expanded corpus is EXPECTED to red (the step's own comment) — so
> GitHub Actions skipped every capture step on every expected-red
> night and the HM-39/HM-40 T3 halves could never execute even when
> their lanes fired (the `if: always()` uploads only ever saw no
> files); (b) `linux-ship-t4.yml`'s macos-reference digest step sets
> `HBR_SDK_ROOT: $(xcrun --sdk iphoneos --show-sdk-path)` as a
> STEP-LEVEL env — GitHub Actions never shell-expands env values, so
> the test reads the LITERAL `$(xcrun ...)` string (the in-step
> `$GITHUB_ENV` exports apply only to SUBSEQUENT steps), the typed
> refusal fires and the job dies exit 101 — the 0/5 lane's root cause,
> provable without runner logs (REPORTED this session, not fixed —
> later row); (c) the claimed-but-missing T3 bodies are really missing
> (grep `#[ignore` over `crates/hbr-casproxy/`, hm80/hm86/hm61 pin
> files: comments only); (d) the T3 tier's features list lacks
> `hbr-sign/corpus,hbr-dist/corpus,hbr-casproxy/corpus`, so hm78/hm82/
> hm85's ignored tests never execute in ANY lane (drift, not done);
> (e) the GitHub Actions API was rate-limited again — no public-run
> read this session; the static evidence stands alone. M1 (HM-39):
> RED-first pin `xtask/tests/lane_wiring.rs::
> hm39_a3_settings_oracle_steps_run_whenever_the_job_is_not_cancelled`
> (A3 quoted verbatim, step-scoped `if:`/tee/upload assertions over
> the REAL workflow file; the captured RED shows the bare
> `run: cargo xtask oracle refresh` step) → repair: both settings-
> oracle steps carry `if: ${{ !cancelled() }}` (a failing refresh/diff
> still fails the job — the ratchet keeps its bite; captures land as
> artifacts for the human commit), tee into
> `$RUNNER_TEMP/hbr-lane-oracle-{refresh,diff}.log` for the public
> failure-diagnostics step. M2 (HM-40, after M1 green end-to-end):
> same contract, same fix, pin
> `hm40_a1_argv_oracle_steps_run_whenever_the_job_is_not_cancelled`
> (A1 quoted verbatim). M3 stretch (HM-61 A4): the MISSING T3 test
> body landed — `crates/hbr-compile/tests/hm61_pins.rs::
> a4_real_two_checkout_roots_share_cas_cache_hits`
> (`#[cfg(feature = "corpus")] #[ignore]`): the REAL `swift-frontend`
> over the REAL `hbr_exec::RealDriver` compiles the identical source
> from two checkout roots with the ADR-0023 flags over ONE shared
> `cas_path` CAS + the `@repo` prefix maps; run A asserts a MISS +
> materialized CAS, run B asserts a HIT — absent-test RED captured
> first (`--list --ignored` listed zero), compile-proof
> `cargo test -p hbr-compile --features corpus --no-run` exit 0.
> Linux prefix proof: `cargo xtask corpus validate` exit 0 (14
> entries); `oracle refresh` / `argv-oracle refresh` refuse honestly
> (exit 2, `refused: true`, name the macOS host); `oracle diff --json`
> / `argv-oracle diff --json` refuse over zero captures (exit 1,
> `HBR-1005`) — never vacuous-pass. Zero status flips, zero plan-prose
> edits (C.8). The FORBIDDEN list held: no ratchet seeding, no runner-
> label change (HM-33 A2 pins tool-version expectations — the five
> runner-capacity refusals are REPORTED as drift, not guessed at), no
> ROADMAP.md edit.

## Gate state (verified this session)

Build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0`, chunked with
clean-between-stages (the session-114 pattern: the one-shot G2 died
twice with os error 28 on the 9.9 GB disk — full `target` wipe before
G1, the check rmeta pruned after G1, test executables pruned after
G2/G3/G5, `target/doc` pruned after G6, dev artifacts wiped before G7).
Verdicts: **G0 `cargo fmt --all --check` exit 0** (one rustfmt pass en
route over the new test code). **G1 `cargo clippy --workspace
--all-targets --all-features -- -D warnings -W clippy::pedantic` exit
0, zero warnings** (one fix en route: `items_after_statements` on the
A4 corpus test's function-local `use`). **G2 `cargo test --workspace
--all-features` exit 0 — 329 `test result: ok` lines, 2404 tests
passed, zero FAILED** (session 114's 2402 + this session's 2 lane
pins; the HM-61 A4 body is `#[ignore]`d by design). **G3 `cargo test
--workspace --benches` exit 0** (43 ok lines). **G5 `r0` exit 0** (294
ok lines). G4 `cargo deny` NOT-RUN (`cargo-deny` is not installed in
this sandbox; zero dependency additions this session — run standalone
where the tool exists). **G6 `RUSTDOCFLAGS="-D warnings" cargo doc
--workspace --no-deps` exit 0.** **G7 `cargo +1.90 check --workspace
--all-targets` exit 0 — RUN** (the 1.90 MSRV toolchain installed this
session). **G8 `cargo xtask api-gate` exit 0.** `cargo xtask
docs-check` exit 0; `cargo xtask ga-check` exit 0; `cargo xtask
mutants-check` exit 0. allow/expect grep over `crates/ xtask/src
xtask/tests` = 0 hits. Examples `xtask/examples/settings_oracle.rs`
and `argv_oracle.rs` both exit 0 (the parity table with
`parity: ok, coverage: 50%` and the per-TU normalized planned argv
with `ours_only: 0`). `cargo xtask gates` (the single runner
invocation) NOT-RUN as one command — it one-shots G2, which died with
os error 28 twice on this disk; every gate the runner defines ran
individually in the runner's order with the runner's exact args (the
session-114 clean-between-stages pattern).

## Explicitly left undone (next milestones)

- All 16 partials stay `partial` (C.7): the queue is the PR body's
  (e) table — HM-62 A2/A3 + HM-80 T3 + HM-86 A2/A3 missing T3 bodies
  (the honest-gap class; next Linux-writable work is writing those
  bodies TDD-first), the T3-tier feature expansion (keep the
  `xtask/tests/corpus.rs` substring intact), the HM-102 env-literal
  patch (exact text in the PR body), the HM-106 BSP `if:` reachability
  (same repair as this session's M1/M2), the runner-capacity drift
  (count refusals separately from real reds).
- HM-39/HM-40's captures need the human-commit loop: tonight's
  artifacts (`settings-oracle` / `argv-oracle`) → verify stamps →
  commit into `tools/oracle/captures/` + `tools/argv-oracle/captures/`
  → the diff verdicts then enforce for real.
- HM-61's A4 is now exactly one open piece: the T3 execution on the
  runner (the body landed and compiles under the lane's feature).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (bare sandbox:
rustup + 1.99.1 + 1.90 need installing first; mind the 9.9 GB disk —
the chunked gate pattern above fits). Read this block, then the PR
body's (e) queue, then `milestones/HM-62.md` fully.
2. If the nightly fired on a head ≥ this branch: read the public
failure diagnostics / `settings-oracle` + `argv-oracle` artifacts from
the run page (the capture steps now run behind expected-red steps),
and fold the real diff verdicts into the scoreboard; commit the
captures only after verifying the stamps (the ratchet enters by human
edit only).
3. Then HM-62's A2/A3 bodies (RED = absent-test, the HM-61 A4
pattern), keeping every existing pin green.
4. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
this file. Zip = full tracked tree + explicit untracked enumeration
(never `git ls-files --others --exclude-standard` alone).

## Session one hundred fourteen (2026-12-21)

> Session one hundred fourteen summary: **the C.9 stop verified a fourth
> time, plus ONE real lane repair (HM-106 A5) and the first-ever
> diagnosis of the red nightly lanes.** The task template's Phase-0
> premise was stale again (HM-03 named as the frontier; re-verified in
> code: F1's `hbr-fs` crate docs are original and name A.6/HM-05, G4
> `cargo deny` runs in `ci.yml` lines 96-107, the G7 MSRV job rides
> `ci.yml` lines 114-129, the F2 fixture builder is pinned by
> `crates/hbr-fs/tests/bench_fixture.rs` — HM-03 `done`, 113 `done` /
> 16 `partial` / 0 `todo`). The 16-partial row audit repeated C.2
> row-by-row from each milestone's Progress log: every open pin is
> T3/T4 hardware-gated (HM-39/40/42/55/61/62/80/82/85/86/106/110 the
> macOS corpus/oracle/codesign lanes, HM-101/102 the `linux-ship-t4`
> T4 lanes, HM-127 the canary, HM-129 A4 the worker-image T4) — zero
> `todo!()`/`unimplemented!()`/TODO markers in production code, zero
> un-gated `#[ignore]` tests, `docs/known-gaps.md` entries all owned.
> NEW evidence the previous four handoffs could not see (the GitHub
> Actions API was rate-limited; this session read the PUBLIC run
> pages): the nightly lanes have never been green — `macos-corpus`
> 0/12 (Dec 10-21: five runner-capacity refusals "The job was not
> acquired by Runner of type hosted", at least two real step failures
> with `Process completed with exit code 101` — runs #2 Dec 11 commit
> `fc30ff41`, #7 Dec 16 commit `cb6d61e`, both before any artifact
> existed), `linux-ship-t4` 0/5 (the `macos-reference` job, exit 101 at
> the digest test step, ~1m15s — before the workspace could have
> compiled, so the failure predates the test body), `canary.yml` and
> `worker-image.yml` zero runs (both landed 2026-12-21, crons un-fired),
> `linux-real-pgr` GREEN 24/25 (the one failure a 2s cancelled PR run).
> The lane repair (the session's real noun, HM-106 A5): the milestone's
> session-86 progress line calls A5 "wired in `.github/workflows/
> macos.yml`" but the BSP step ran only the a5 harness half — the live
> conversation `tools/bsp/record-session.sh` was never invoked, and
> `target/debug/hobereau` (the argv the script spawns) is built by no
> earlier lane step (the corpus run builds `build/bin`), so the live
> half could never execute even on a green lane. Repair: the BSP step
> builds `-p hbr-cli`, runs the harness half, invokes the script; the
> toolchain-install/T3-tier/BSP steps tee their output and every macos
> job in both lanes gains an `if: failure()` step printing the captured
> output into `$GITHUB_STEP_SUMMARY` (public) — the next red run
> diagnoses itself. Pinned by `xtask/tests/lane_wiring.rs` 3/3 RED
> first. Verified locally: the a5 harness half passes on Linux over a
> copy of `examples/hello-macos`; the script's honest no-sourcekit-lsp
> refusal exits 1 naming the reason. Zero status flips, zero plan-prose
> edits (C.8; the one milestone edit is HM-106's own Progress log per
> C.1.7). deps re-verified in code: HM-126 (`xtask/src/release.rs::
> build_artifact` line 258, `rebuild_check` line 288), HM-99
> (`crates/hbr-remote/src/runner.rs::RemoteRunner` line 41 +
> `action_spec` line 140; `crates/hbr-remote/src/worker.rs::
> WorkerAgent` line 32 + `probe` line 47 + `accept` line 100); done-row
> spot-checks HM-110 (`crates/hbr-xcodegen/src/generate.rs::
> generate_project` line 209 + `canonical.rs::canonicalize` line 143;
> workspace member line 39) and HM-88 (`crates/hbr-device/src/devices.rs::
> parse_device_list` line 87 + `resolve_destination` line 188; workspace
> member line 33).

## Gate state (verified this session)

Bare sandbox bootstrapped this session (rustup 1.29.4; toolchains 1.99.1
pinned by `rust-toolchain.toml` and 1.90 for G7; cargo-deny and `ship`
installed). Build env `CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
CARGO_PROFILE_TEST_DEBUG=0` with the clean-between-stages pattern (the
single-shot G2 died at os error 28 mid-link — the 9.9G disk; G2/G5 re-ran
the chunked way, four crate groups with the test artifacts pruned between
groups). Verdicts: **G0 `cargo fmt --all --check` exit 0. G1
`cargo clippy --workspace --all-targets --all-features -- -D warnings -W
clippy::pedantic` exit 0** (the first run failed 101 on the new pin
suite's own `doc_lazy_continuation` doc quotes — fixed at the root and
re-run green; zero diagnostics). **G2 `cargo test` chunked exit 0 — 329
`test result: ok` lines, zero FAILED, 2402 tests passed** (session 113's
2399 + this session's 3 `lane_wiring` pins). G3 `cargo test --workspace
--benches` exit 0. **G5 `r0` chunked exit 0 — 294 ok lines, zero
FAILED** (293 + the HM-33 workflow pin that this session's first
macos.yml edit had broken and the repair restored). **G4 `cargo deny
check licenses bans` exit 0** ("bans ok, licenses ok"). G6
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` exit 0.
G7 `cargo +1.90 check --workspace --all-targets` exit 0 (the six known
1.90-only warnings in other rows' pin files — hm93/hm82/hm102 —
unchanged, twice-ratified, none under 1.99). `cargo xtask docs-check`
exit 0 (129/129); `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30
matrix rows, 8 claims rows, 6 frozen schemas, 23 audit entries, 90
links, 7 known gaps, 2 release checks). allow/expect grep over crates/
xtask/ = 0 hits (the only allows are the two rationaled
`[workspace.lints.clippy]` entries). YAML validity asserted
(`yaml.safe_load`) on both edited workflows; `sh -n` on the lane script.


> Session one hundred thirteen summary: **the C.9 stop, verified a
> third time — zero eligible rows (the sixteen-partial audit repeated
> row-by-row against the open pins), the worker-image conditional
> re-checked from a FRESH CLONE (the manifest still ships unrecorded —
> nothing to ingest), and the FULL gate suite green from a bare
> sandbox (rustup and both toolchains installed this session), zero
> code deltas, zero status flips.** The task template's Phase-0
> premise is stale again (`grep -l '^status: todo' milestones/*.md`
> finds ZERO; 113 `done` / 16 `partial`). The per-row audit (C.2,
> lowest-ID-not-done with deps done in code) re-verified each open
> half from the milestone tails: HM-39/40 the T3 real-xcodebuild
> captures (macos.yml, cron 02:30), HM-42 slice c's A4 T3 trace
> (`a4_real_explicit_module_builds_touch_no_implicit_cache_path`,
> macos.yml), HM-55 A4 T3 corpus, HM-61 A4 cross-root T3,
> HM-62 A2/A3 T3, HM-80 the T3 codesign oracles, HM-82 the A2
> codesign-parity oracle golden + A4, HM-85 A4's T3/T4 stapler
> halves, HM-86 A2's pkgutil/installer + A3's hdiutil halves, HM-106
> A5 sourcekit-lsp corpus, HM-110 A4's real `xcodebuild -list`
> acceptance (all macos-corpus), HM-101/102 the T4 pins
> (linux-ship-t4.yml, cron 03:30 — no Apple SDK on any Linux
> sandbox), HM-127 the canary lane's first real run (canary.yml,
> cron 03:45), HM-129 A4's T4 execution (worker-image.yml, cron
> 04:30) — every remaining noun lane-gated with its nightly CI
> wired, so no row is eligible and the session is the C.9 stop.
> The handoff's one conditional task was re-checked first: the
> worker-image lane has STILL not landed a record — the fresh clone
> shows `git log -- tools/worker-image/` ending at 646668d1 and
> `tools/worker-image/declared-fingerprint.json` shipping both
> digests empty, so there is nothing to ingest into A4 (the GitHub
> Actions API stayed rate-limited from this sandbox; the repo-state
> evidence is the ground available). deps re-verified in code:
> HM-126 (`xtask/src/release.rs::build_artifact` line 258,
> `rebuild_check` line 288), HM-99 (`crates/hbr-remote/src/runner.rs::
> RemoteRunner` line 41 + `action_spec` line 140; `crates/hbr-remote/
> src/worker.rs::WorkerAgent` line 32 + `probe` line 47 + `accept`
> line 100); done-row spot-checks HM-110 (`crates/hbr-xcodegen/src/
> generate.rs::generate_project` line 209 + `canonical.rs::
> canonicalize` line 143; workspace member line 39) and HM-88
> (`crates/hbr-device/src/devices.rs::parse_device_list` line 87 +
> `resolve_destination` line 188; workspace member line 33). Zero
> status flips, zero plan-prose edits (C.8), zero code deltas (the
> tree is clean apart from this status block).

## Gate state (verified this session)

Bare sandbox bootstrapped this session: rustup 1.29.4; toolchains
1.99.1 (pinned by `rust-toolchain.toml`) and 1.90 MSRV installed for
G7; cargo-deny and `ship` 0.2.1 installed. Build env
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0
CARGO_PROFILE_TEST_DEBUG=0` with `cargo clean` + the
`rm -rf target/doc target/debug/examples` prune between stages (the
9.9G rootfs dipped to 896M before the mid-suite clean — the
clean-between-stages pattern held). G0 `cargo fmt --all --check`
exit 0. G1 `cargo clippy --workspace --all-targets --all-features
-- -D warnings -W clippy::pedantic` exit 0 (3m33s, zero diagnostics).
G2 `cargo test --workspace --all-features` exit 0 — **328 `test
result: ok` lines, zero FAILED, 2399 tests passed** (matches session
one hundred twelve exactly). G3 `cargo test --workspace --benches`
exit 0 (43 ok lines). G4 `cargo deny check licenses bans` **exit 0 —
RUN** ("bans ok, licenses ok"). G5 `cargo test --workspace
--all-features r0` exit 0 (293 ok lines). G6 `RUSTDOCFLAGS="-D
warnings" cargo doc --workspace --no-deps` exit 0, zero warnings
(the doc tree pruned after). G7 `cargo +1.90 check --workspace
--all-targets` **exit 0 — RUN**: the same six pre-existing
MSRV-lint warnings in OTHER rows' pin files surface only under 1.90
(`hm93_pins.rs` 4 — the coverage env/argv imports + dead fns,
`hm82_pins.rs:10` unused import, `hm102_pins.rs` dead fn) — same
class and inventory sessions one hundred eleven/twelve reported;
none under 1.99 where G1's `-D warnings` is green; left untouched
(other rows' files, zero functional gain, twice-ratified verdict).
G8 api-gate NOT-RUN (no nightly slice of disk this session next to
the two installed toolchains; `xtask/src/api.rs::PUBLISHED_CRATES =
[hbr-cli, hbr-plugin-sdk]` and zero code deltas exist this session,
so no published crate's public API changed). allow/expect grep over
src/ crates/ tests/ benches/ examples/ build.rs = 0 hits (the only
allows are the two rationaled `[workspace.lints.clippy]` entries —
`result_large_err`, `struct_excessive_bools`, rationale comments
re-read this session). `cargo xtask docs-check` exit 0 (129/129);
`cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix rows,
8 claims rows, 6 frozen schemas, 23 audit entries, 90 links,
7 known gaps, 2 release checks); `cargo xtask mutants-check` exit 0
(3 floors, 3 history entries).

## Explicitly left undone (next milestones)

- **HM-129 stays the frontier partial** — slices a-d all landed; the
  open piece is exactly A4's T4 execution: the lane
  (`.github/workflows/worker-image.yml`) runs `packer build`, the
  in-image enrollment posts the record, the ignored pin enforces the
  equality, and a human commit records the posted digests into
  `tools/worker-image/declared-fingerprint.json`. Nothing to ingest
  yet: the manifest still ships unrecorded (re-verified from the
  fresh clone this session).
- The fifteen hardware-gated partials stay blocked-external (HM-39/
  40/42/55/61/62/80/82/85/86/101/102/106/110/127 — each with its
  wired nightly lane, re-verified row-by-row this session).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (bare sandbox:
rustup + 1.99.1 + 1.90 + cargo-deny + ship need installing first —
the whole bootstrap fits one background command; mind the 9.9G disk
with `cargo clean` + the doc prune between gate stages). Read this
block, then the tail of `milestones/HM-129.md` (session 110/111
Progress lines) and `tools/worker-image/README.md`.
2. If the worker-image lane has run, take its uploaded
`worker-enrollment-record` artifact, verify the digests against the
pinned stamps, and commit them into `tools/worker-image/
declared-fingerprint.json` — the next lane run then enforces the
real `ImageVerdict::Equal` and A4 closes.
3. Otherwise the row audit repeats (C.2) and the session is the C.9
stop with the gate suite re-verified — the gate suite is proven to
fit the disk with the clean-between-stages pattern (G4/G7 included;
G8 still needs a nightly slice of disk nothing else wants).

## Session one hundred twelve (2026-12-21)

> Session one hundred twelve summary: **the C.9 stop, verified harder —
> zero eligible rows (all sixteen partials re-audited as
> lane-gated/blocked-external), the FULL gate suite green including the
> two gates session one hundred eleven could not run (G4 RUN, G7 RUN
> with the 1.90 toolchain installed), and the delivery ritual.** The
> row audit repeated the eligibility rule fresh (C.2: lowest-ID row not
> done whose depends_on are done in code): HM-39/40/42/55/61/62 the
> macOS corpus/oracle T3 halves (`macos.yml`, cron `30 2 * * *`),
> HM-80/82/85/86 the codesign/notary/stapler/pkgutil/hdiutil oracle
> halves (same lane), HM-101/102 the T4 cross-compile and cross-host
> identity halves (`linux-ship-t4.yml`), HM-106 the sourcekit-lsp
> corpus T3 (macos.yml), HM-110 the xcodegen T3 (macos.yml carries the
> xcodegen lane), HM-127 the xcode-canary (`canary.yml`), HM-129 the
> worker-image T4 execution (`worker-image.yml`) — every remaining
> noun hardware- or lane-gated with its nightly CI wired, so no row is
> eligible and the session is the C.9 stop with the gate suite
> re-verified. The handoff's one conditional task was checked first:
> the worker-image lane has NOT landed a record —
> `tools/worker-image/declared-fingerprint.json` still ships both
> digests empty and `git log -- tools/worker-image/` ends at the
> unrecorded manifest commit (6cf121cd), so there is nothing to
> ingest into A4 (the GitHub Actions API was rate-limited from this
> sandbox; the repo-state evidence is the ground available). deps
> re-verified in code: HM-126 (`xtask/src/release.rs::build_artifact`
> line 258, `rebuild_check` line 288), HM-99 (`crates/hbr-remote/src/
> runner.rs::RemoteRunner` line 41 + `action_spec` line 140;
> `crates/hbr-remote/src/worker.rs::WorkerAgent` line 32 + `probe`
> line 47 + `accept` line 100); done-row spot-checks HM-95
> (`crates/hbr-device/src/xctrace.rs::record_argv` line 145,
> `export_argv` line 188) and HM-124 (`crates/hbr-cli/src/cli.rs::
> doctor_bundle_command_exit` line 1715 + `issue_command_exit` line
> 1758; `crates/hbr-cli/src/support.rs::write_bundle` line 192). Zero
> status flips, zero plan-prose edits (C.8), zero code deltas (the
> tree is clean apart from this status block — `git diff Cargo.lock`
> is 0 lines).

## Gate state (verified this session)

Fresh sandbox (rustup 1.29.4; toolchains 1.99.1 pinned by
`rust-toolchain.toml` + 1.90 MSRV installed for G7; cargo-deny 0.22.3
and `ship` installed this session). Build env `CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` with `cargo
clean` + `rm -rf target/doc target/debug/examples` between stages
(9.9G rootfs peaked at 87% before the doc prune). G0 `cargo fmt --all
--check` exit 0. G1 `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` exit 0. G2 `cargo
test --workspace --all-features` exit 0 — **328 `test result: ok`
lines, zero FAILED, 2399 tests passed** (full log captured; the count
matches session one hundred eleven exactly). G3 `cargo test
--workspace --benches` exit 0 (43 ok lines). G4 `cargo deny check
licenses bans` **exit 0 — RUN this session** ("bans ok, licenses ok";
session one hundred eleven's not-run verdict superseded). G5 `cargo
test --workspace --all-features r0` exit 0 (293 ok lines). G6
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` exit 0,
zero warnings. G7 `cargo +1.90 check --workspace --all-targets`
**exit 0 — RUN this session**: 6 pre-existing MSRV-lint warnings in
OTHER rows' pin files surface only under 1.90 (`hm102_pins.rs:957`
dead fn, `hm93_pins.rs:16/26/628/646` unused imports + dead fns,
`hm82_pins.rs:10` unused import) — same class and inventory session
one hundred eleven reported; none under 1.99 where G1's `-D warnings`
is green; left untouched (other rows' files, zero functional gain).
G8 api-gate NOT-RUN (nightly + cargo-public-api do not fit the disk
next to the two installed toolchains; `xtask/src/api.rs::
PUBLISHED_CRATES = [hbr-cli, hbr-plugin-sdk]` and zero code deltas
exist this session, so no published crate's public API changed).
allow/expect grep over src/ crates/ tests/ benches/ examples/
build.rs = 0 hits (the only allows are the two rationaled
`[workspace.lints.clippy]` entries). `cargo xtask docs-check` exit 0
(129/129); `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30 matrix
rows, 8 claims rows, 6 frozen schemas, 23 audit entries, 90 links, 7
known gaps, 2 release checks); `cargo xtask mutants-check` exit 0 (3
floors, 3 history entries). The G2 pass includes the docs-site
staleness ratchet (zero failures — no diagnostic codes were appended
this session).

## Explicitly left undone (next milestones)

- **HM-129 stays the frontier partial** — slices a-d all landed; the
  open piece is exactly A4's T4 execution: the lane
  (`.github/workflows/worker-image.yml`) runs `packer build`, the
  in-image enrollment posts the record, the ignored pin enforces the
  equality, and a human commit records the posted digests into
  `tools/worker-image/declared-fingerprint.json` (the stamps move with
  them — the HM-39/40 captures ratchet). Nothing to ingest yet: the
  manifest still ships unrecorded.
- The fifteen hardware-gated partials stay blocked-external (HM-39/40/
  42/55/61/62/80/82/85/86/101/102/106/110/127 — each with its wired
  nightly lane).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (mind the 9.9G
disk: `cargo clean` between gate stages and the `rm -rf target/doc
target/debug/examples` prune after G6 are the working pattern). Read
this block, then the tail of `milestones/HM-129.md` (session 111/112
Progress lines) and `tools/worker-image/README.md`.
2. If the worker-image lane has run, take its uploaded
`worker-enrollment-record` artifact, verify the digests against the
pinned stamps, and commit them into `tools/worker-image/
declared-fingerprint.json` — the next lane run then enforces the real
`ImageVerdict::Equal` and A4 closes.
3. Otherwise the row audit repeats (C.2) and the session is the C.9
stop with the gate suite re-verified — keep G4/G7 in the runnable set
now that both toolchains and cargo-deny are proven to fit the disk
with the clean-between-stages pattern; G8 still needs a nightly
slice of disk nothing else wants.

## Session one hundred ten (2026-12-21)

> Session one hundred eleven summary: **HM-129 slice d (the reference
> image recipe's declared-fingerprint contract, A4's T2-provable half)
> — the frontier row advanced with the contract engine, the REAL
> recipe artifacts, the enrollment edge and the wired T4 lane.** The
> eligibility audit re-established the frontier honestly: the task
> template's Phase-0 premise stays stale (`grep -l '^status: todo'
> milestones/*.md` finds ZERO; 113 `done` / 16 `partial` — zero status
> flips, zero plan-prose edits, C.8), and the 16-partial audit split
> fifteen blocked-external rows (each open pin hardware-gated with its
> nightly lane already wired: HM-39/40/42/55/61/62 the macOS
> corpus/oracle lanes in `macos.yml`, HM-80/82/85/86 the codesign/
> notary/pkgutil/hdiutil oracles, HM-101/102 `linux-ship-t4.yml`,
> HM-106 the sourcekit-lsp corpus lane, HM-110 the `xcodegen-t3` lane,
> HM-127 `canary.yml`) from **HM-129 slice d, whose remaining nouns
> were NOT all hardware-gated** — the recipe, the declared manifest,
> the equality harness and the lane did not exist in-repo, so session
> 110's blanket blocked-external call is corrected here (reported in
> the PR Drift section; the milestone file's Goal/Scope/FENCE/pin text
> untouched). Landed: the contract engine `crates/hbr-remote/src/
> image.rs` (`DeclaredFingerprint::parse` — fail-closed over the exact
> `worker-image-declared-v1` schema, the REAL advertisement wire
> constants `PROPERTY_TOOLCHAIN_FINGERPRINT`/`PROPERTY_SDK_FINGERPRINT`
> as the only property names, the toolchain fingerprint required,
> strictly-sorted properties, recorded values 64-hex-or-empty;
> `recipe_verdict` — the equality engine over the real
> `WorkerAgent::advertises` output, an unrecorded declaration never
> passes (`ImageVerdict::Unrecorded`), a recorded disagreement is the
> typed `Mismatch` naming both digests) with `HBR-1920`
> `worker_image_recipe_invalid` / `HBR-1921`
> `worker_image_fingerprint_mismatch` appended to the registry block
> (codegen 565 constants) and the mapped `RemoteError` variants; the
> REAL artifacts `tools/worker-image/recipe.pkr.hcl` (the verified
> `packer` + `tart-cli` builder HCL — plugin block, clone from the
> pinned base, binary uploads, the in-guest enrollment through
> `xcode-select -p` + the `worker_enroll` edge, the record download;
> plugin syntax checked against the published `cirruslabs/tart`
> configuration reference) and `tools/worker-image/declared-
> fingerprint.json` (ships UNRECORDED — the HM-39/40 captures pattern:
> the lane's artifacts land as a human commit, never a faked T4
> digest) + `tools/worker-image/README.md`; the enrollment edge
> `crates/hbr-remote/examples/worker_enroll.rs` (the real probe +
> fingerprint walk posting `worker-enrollment-record-v1` — the replay
> path `WorkerAgent::from_fingerprints` was built for; honest `HBR-1917`
> refusal smoke-run on the Linux sandbox) and the `build_farm` example
> extended to all four slices (exit 0: the enrolled advertisement, the
> accept/refuse verdicts, the e2e sandbox run, the autoscaler verdicts,
> the shipped manifest's honest `Unrecorded` verdict, the recorded
> mismatch refusal). Pins `crates/hbr-remote/tests/hm129_slice_d.rs`
> 4/4 green (A4 quoted verbatim: the equality over a recorded replay,
> the typed mismatch, the checked-in manifest's vacuous-pass refusal,
> the fail-closed contract) + the `#[cfg(feature = "worker-image-t4")]
> #[ignore]`d T4 pin wired in the NEW `.github/workflows/
> worker-image.yml` (macos-latest, nightly 04:30 UTC + dispatch: brew
> tart + packer, `packer build` posts the record, the ignored pin
> enforces the equality through the same engine, the record uploaded as
> the manifest's digest source). Status stays `partial` (C.7): A4's T4
> execution — the image build and the probe equality — is the lane's.
> deps re-verified in code: HM-126 (`xtask/src/release.rs::
> build_artifact` line 258, `rebuild_check` line 288), HM-99
> (`crates/hbr-remote/src/runner.rs::RemoteRunner` line 41 +
> `action_spec` line 140; `crates/hbr-remote/src/worker.rs::
> WorkerAgent` line 32 + `probe` line 47 + `accept` line 100);
> done-row spot-checks HM-33 (`xtask/src/corpus.rs` wired in
> `main.rs` + the `macos.yml` lane) and HM-73 (`crates/hbr-daemon/src/
> client.rs::build_via_daemon` line 65). Micro-debt: the docs-site
> staleness ratchet caught the regenerated diagnostics page (HBR-1920/
> 1921 missing from the committed reference) — `cargo xtask docs-site
> generate` and green on the full G2 rerun (the session-108 failure
> class, fixed at the root). Roadmap state: HM-129 `partial` with
> slices a-d landed (T1/T2 fully green; only the T4 lane execution
> open), fifteen partials blocked-external.

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 installed via `--profile minimal`;
`ship` 0.2.1 installed from `elcoosp/ship --locked`). G0 `cargo fmt
--all --check` exit 0. G1 `cargo clippy --workspace --all-targets
--all-features -D warnings -W clippy::pedantic` exit 0 (one fix en
route: `image.rs`'s `map(..).unwrap_or(..)` → `map_or`, pedantic). G2
`cargo test --workspace --all-features` exit 0 — **328 `test result:
ok` lines, zero FAILED** (the first pass failed exactly the docs-site
staleness test `a1_check_fails_when_generated_output_is_stale` — the
committed diagnostics page lacked HBR-1920/1921; regenerated and green
on the full rerun). G3 `cargo test --workspace --benches` exit 0 (43
ok lines). G4 deny NOT-RUN (`cargo-deny` is not installed in this
sandbox; **no dependency additions this session — `git diff Cargo.lock`
is 0 lines**, so the last verified G4 verdict carries). G5 `cargo test
--workspace --all-features r0` exit 0 (293 ok lines). G6
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` exit 0,
zero warnings. G7 `cargo +1.90 check --workspace --all-targets` **exit
0 — RUN this session** (the 1.90 toolchain fit the disk): 3 pre-
existing MSRV-lint warnings in OTHER rows' pin files surface only
under 1.90 (`hm102_pins.rs::ship_with_the_real_toolchain` dead_code,
`hm82_pins.rs` + `hm93_pins.rs` unused imports) — none in this
session's files, none under 1.99 where G1's `-D warnings` is green;
left untouched (other rows' files, zero functional gain). G8 api-gate
NOT-RUN (nightly + cargo-public-api do not fit the sandbox;
`xtask/src/api.rs::PUBLISHED_CRATES = [hbr-cli, hbr-plugin-sdk]` —
hbr-remote is not snapshotted and no published crate's public API
changed). `cargo xtask docs-check` 129/129; `cargo xtask ga-check`
exit 0 (9 gates, 0 unmet, 30 matrix rows, 8 claims rows, 6 frozen
schemas, 23 audit entries, 90 links, 7 known gaps, 2 release checks);
`cargo xtask mutants-check` ok (3 floors, 3 history entries).
allow/expect grep over crates/ xtask/ tests/ examples/ benches/ = 0
(no new allows). Build env: `CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` — the disk
ceiling hit 100% three times (9.9G rootfs; two G2 attempts died at the
link stage with `ld terminated with signal 7 [Bus error]` and one rustc
temp-dir ENOSPC); fixed by `cargo clean` + one clean G2 pass + pruning
`target/doc` and `target/debug/examples` between stages, and the
check-profile G7 after the doc prune.

## Explicitly left undone (next milestones)

- **HM-129 stays the frontier partial** — slices a-d all landed; the
  open piece is exactly A4's T4 execution: the lane
  (`.github/workflows/worker-image.yml`) runs `packer build`, the
  in-image enrollment posts the record, the ignored pin enforces the
  equality, and a human commit records the posted digests into
  `tools/worker-image/declared-fingerprint.json` (the stamps move with
  them — the HM-39/40 captures ratchet).
- The fifteen hardware-gated partials stay blocked-external (HM-39/40/
  42/55/61/62/80/82/85/86/101/102/106/110/127 — each with its wired
  nightly lane).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0` (mind the 9.9G
disk: `cargo clean` between gate stages is the working pattern). Read
this block, then the tail of `milestones/HM-129.md` (session 111's
Progress line) and `tools/worker-image/README.md`.
2. If the worker-image lane has run, take its uploaded
`worker-enrollment-record` artifact, verify the digests against the
pinned stamps, and commit them into `tools/worker-image/
declared-fingerprint.json` — the next lane run then enforces the real
`ImageVerdict::Equal` and A4 closes.
3. Otherwise the row audit repeats: no eligible row remains (the
sixteen partials are either lane-gated (HM-129) or blocked-external),
so the session is the C.9 stop with the gate suite re-verified —
prioritize G4/G8 where the tools fit the disk.

## Session one hundred ten (2026-12-21)

> Session one hundred ten summary: **no eligible row — the session is
> the C.9 stop with the full gate suite re-verified, one gate-blocking
> flake fixed at its root, and delivery.** Recon re-established the
> Phase-0 premise stale: `grep "^status: todo" milestones/*.md` finds
> ZERO (113 `done`, 16 `partial`) — the ~24-row ratchet named by the
> task template was completed by earlier sessions (each partial's log
> carries its ratchet line, e.g. `milestones/HM-39.md` 2026-12-09), so
> zero status flips and zero plan-prose edits happened here (C.8). The
> eligibility audit then verified all 16 partials blocked-external from
> each milestone's own Progress log + Status row (HM-39/40/42/55/61/62/
> 80/82/85/86/101/102/106/110/127/129): the open halves are the T3
> real-tool captures, the codesign/notary/pkgutil/hdiutil oracles, the
> sourcekit-lsp corpus lane, the T4 cross-host/Tart lanes — each with
> its CI wired (`macos.yml`, `canary.yml`, `linux-ship-t4.yml`). The
> frontier row HM-129 keeps only slice d (A4 image recipes, T4) open.
> deps re-verified in code: HM-126 (`xtask/src/release.rs::
> build_artifact`/`rebuild_check`), HM-99 (`crates/hbr-remote/src/
> runner.rs::RemoteRunner`, `crates/hbr-remote/src/worker.rs::
> WorkerAgent::probe/accept`); done-row spot-checks HM-28
> (`crates/hbr-link/src/archive.rs::write_archive`/`read_archive`) and
> HM-29 (`crates/hbr-bundle/src/assemble.rs::assemble`,
> `bundle_digest`). The real noun the session touched is the HM-66 pin
> suite's fixture hygiene: its first G2 pass FAILED
> `t2_sdkroot_auto_resolves_the_newest_sdk_of_the_platform` — the fake
> developer dir was named with a fresh `Instant`'s elapsed (~50-300 ns),
> so the two concurrent tests could share one temp root and the broken
> `WatchOS11.0.sdk` of one test bled into the other's `SdkUnresolved`
> assertion; fixed in `crates/hbr-toolchain/tests/hm66_pins.rs` with the
> repo's pid+serial pattern (`hbr-remote/src/sandbox.rs`
> `SANDBOX_SERIAL`) — 20/20 consecutive binary runs green after, and
> the chunked G2 re-ran fully green. Micro-debt: the stale tracked root
> `pr-body.md` (session-ninety HM-110 content, last touched by `feat:
> docs site engine`, referenced nowhere) removed per the gitignored
> `.github/pr-body.md` contract. Roadmap state: unchanged — every row
> done or blocked-external.**

## Gate state (verified this session)

Fresh sandbox (rustup installed 1.99.1 active + 1.90.0 for G7; ship
0.2.1 and cargo-deny 0.22.3 installed). G0 `cargo fmt --all --check`
exit 0. G1 clippy `--workspace --all-targets --all-features -D warnings
-W clippy::pedantic` exit 0, zero findings. G2 `cargo test --workspace
--all-features` GREEN the chunked way (the 9.9G disk ceiling; four
crate groups, test executables pruned between groups): 64+64+82+117 =
327 `test result: ok` lines, zero FAILED, every group exit 0, all 35
members covered exactly once — the first pass caught the hm66 fixture
race above, fixed, re-run green. G3 `cargo test --workspace --benches`
exit 0 (43 ok lines). G4 `cargo deny check licenses bans` exit 0 (first
green deny since session 106's NOT-RUNs; lockfile untouched). G5
`cargo test --workspace --all-features r0` GREEN the chunked way
(57+59+72+104 = 292 ok lines, zero FAILED; the single-shot attempt died
at os error 28 on hbr-compile). G6 `RUSTDOCFLAGS="-D warnings" cargo
doc --workspace --no-deps` exit 0. G7 `cargo +1.90 check --workspace
--all-features` exit 0. G8 api-gate NOT-RUN (nightly +
cargo-public-api do not fit the disk beside the 1.99 artifacts; the
committed snapshots are untouched — the only source change is a test
file no snapshot covers). allow/expect grep over crates/ xtask/
examples/ bench/ fuzz/ = 0 (no suppressions; the repo has no
top-level src/, tests/, benches/ or build.rs). `cargo xtask docs-check`
129/129 exit 0; `cargo xtask ga-check` exit 0 (9 gates, 0 unmet, 30
matrix rows, 8 claims rows, 6 frozen schemas, 23 audit entries, 90
links, 7 known gaps, 2 release checks; the HM-126 install/upgrade half
stays blocked on two tagged prior minors). Build env
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`, target pruned between
gates. Conflict features: none — G1/G2/G3/G5/G7 all ran
`--all-features`.

## Explicitly left undone (next milestones)

- **No eligible row remains** (unchanged from session 109): HM-129's
  only open slice is d (A4, T4 Tart/Packer); the fifteen other partials
  are each blocked-external on T3/T4 halves with CI wired — re-verified
  this session from their progress logs with the CI filenames named in
  the PR body.
- HM-126's install/upgrade half still rides two tagged minors (CI, per
  session 106).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block. There is still NO in-sandbox row: pick work only if a T3/T4
macOS host (or beta/Tart host) is available or a new roadmap lands —
the blocked-external list in `.github/pr-body.md` section (a) names
each row's lane.
2. If hardware exists: HM-129 slice d (A4 image recipes) first, then
the HM-127 canary (beta host), then the HM-39/40 xcodebuild captures —
everything rides existing workflows.
3. Session hygiene: the tree is dirty (the hm66 fix, the pr-body.md
removal, this file, `.github/pr-body.md`); refresh `ship.toml`
(base_commit = `git rev-parse HEAD`), `.github/pr-body.md`, and this
file. Zip = full tracked tree + explicit untracked enumeration (never
`git ls-files --others --exclude-standard` alone). G2/G5 chunked where
the disk is under ~4G free; G4/G8 standalone where the tools fit.

## Session one hundred nine (2026-12-21)

> Session one hundred nine summary: **HM-129 (`build_farm`, stays
> `partial` with only the T4 slice open) — slices b+c landed in one
> session. Slice b is the worker execution edge (`crates/hbr-remote/src/
> sandbox.rs`: `WorkerSandbox::run` fetches the `Action`/`Command`
> through the REAL `BlobBackend` gRPC lane, refuses mismatches and
> escapes BEFORE any directory exists (`WorkerAgent::accept` rides
> `HBR-1916`; `is_inside_sandbox` is the new typed `HBR-1918`
> containment gate), materializes the input tree by recursive
> `Directory` fetch, spawns the command through the REAL
> `hbr-exec::RealDriver` seam (`.env_clear` + exactly the declared
> variables is the clean environment; `fresh_dir`'s pid+serial
> `hbr-sandbox-<pid>-<n>` is the ephemeral directory), uploads the
> declared outputs into the CAS and removes the sandbox on EVERY exit
> path — a failed removal is the typed `HBR-1919`, never a silent
> leak), with the registry block's next codes appended (`HBR-1918`
> `worker_sandbox_escape`, `HBR-1919` `worker_sandbox_failed`; `cargo
> xtask codegen` wrote 563 constants) and the typed
> `RemoteError::WorkerSandboxEscape`/`WorkerSandbox` variants mapped.
> Slice c is the autoscaler (`crates/hbr-remote/src/autoscaler.rs`: the
> pure `decide` over `QueueDepth`/`PoolState`/`ScalePolicy` —
> `ceil(waiting/capacity)` raised to the warm floor, capped at the
> ceiling, the signed delta; `QueueDepth::of_platform_properties`
> counts the client-lowered platform lists and
> `PoolState::of_advertisements` counts the enrolled `WorkerAgent`s, so
> the policy speaks one fingerprint vocabulary by construction;
> `ScalePolicy::new` refuses a zero capacity or an inverted range).
> Pins 2/4 and 3/4 (`crates/hbr-remote/tests/hm129_slice_b.rs` 3 tests
> with A2 quoted verbatim — the e2e over the mock REAPI transport with a
> REAL child process: the clean-env proof (`HBR_DECLARED` present,
> `HOME=`/`PATH=` absent), distinct `hbr-sandbox-` dirs per run, the
> outputs fetched back through their digests, the leak test empty root
> after success, exit-3 result, missing-output refusal, spawn failure,
> fingerprint refusal and both escape shapes; `sandbox.rs` 4 T1 unit
> tests; `crates/hbr-remote/tests/hm129_slice_c.rs` 3 tests with A3
> verbatim — the 8-row golden decision table, the purity double-decide,
> per-fingerprint independence through the real advertisements, the
> edge shapes; `autoscaler.rs` 2 T1 unit tests). Evidence: example
> `crates/hbr-remote/examples/build_farm.rs` runs all three slices —
> enrollment, accept + two refusals, the e2e execution (exit 0, input
> echoed, `sandbox cleaned up: yes (no leak)`) and the autoscaler
> verdicts (IN 2 over three enrolled, OUT 1 for the cold fingerprint).
> Micro-debt: G6 caught slice a's broken intra-doc link
> (`hbr_toolchain::fingerprint::fingerprint` — the crate-root
> re-export beside the module mis-resolves), fixed as plain code text;
> the `docs/site/src/reference/diagnostics.md` staleness was regenerated
> for the two new codes (the G2 staleness tests caught it as designed);
> HM-129's body-table `| Status | todo` now mirrors the front matter.
> Roadmap state: with slices b+c, every one of the 129 rows is done or
> blocked-external — the fifteen other partials' open halves were
> re-audited this session and are all hardware-gated with CI wired
> (HM-39/40/42/55/61/62/80/82/85/86/101/102/106/110/127).**

## Gate state (verified this session)

Fresh sandbox (rustup 1.99.1 + 1.90.0 installed; rustfmt/clippy via
1.99.1). G0 `cargo fmt --all --check` exit 0. G1 clippy `--workspace
--all-targets --all-features -D warnings -W clippy::pedantic` exit 0
(ten pedantic findings fixed at their roots en route — the six sandbox/
autoscaler casts and map_or shapes, one test cast, three example
shapes; no allow attributes). G2 `cargo test --workspace
--all-features` GREEN the chunked way — the 9.9G sandbox disk cannot
hold the full workspace's test binaries plus their run-time temp stores
at once (the first two whole-suite attempts died on `os error 28`
mid-execution with no code failures), so the gate ran as four crate
groups with the freshly built test executables pruned between groups
(`scripts/g2_chunks.sh` — the session-108 discipline made scripted):
327 `test result: ok` lines, zero `test result: FAILED`, every group
exit 0. G3 `cargo test --workspace --benches` exit 0 (43 ok lines).
G4 deny NOT-RUN (`cargo-deny` is not installed; no dependency additions
this session — nothing new to deny; run standalone where the tool
exists). G5 `cargo test --workspace --all-features r0` GREEN the same
chunked way (292 ok lines, zero FAILED). G6 `RUSTDOCFLAGS="-D warnings"
cargo doc --workspace --no-deps` exit 0 (one fix en route: slice a's
broken intra-doc link). G7 `cargo +1.90 check --workspace
--all-features` exit 0 — the 1.90.0 toolchain installed this session,
so the MSRV half is GREEN for the first time since session 107.
G8 api-gate NOT-RUN (nightly/cargo-public-api do not fit the disk; the
committed snapshots are untouched — hbr-remote gains additive exports
only). `cargo xtask docs-check` 129/129; `cargo xtask ga-check` exit 0
(9 gates, 0 unmet, 30 matrix rows, 8 claims rows, 6 frozen schemas, 23
audit entries, 90 links, 7 known gaps, 2 release checks). Build env:
`CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0` with target pruning
between gates (the 9.9G ceiling). allow/expect grep over src/ crates/
tests/ benches/ examples/ build.rs = 0 (no new allows). Conflict
features: none — G1/G2/G3/G5/G7 all ran `--all-features`.

## Explicitly left undone (next milestones)

- **No eligible row remains**: HM-129's T2-provable slices are done;
  slice d (A4, golden VM image recipes Tart/Packer validated by probe
  fingerprint) is T4 hardware-gated — a macOS host with Tart/Packer
  must run the recipe and the probe; the row stays `partial` per C.7.
  The fifteen other partials (HM-39/40/42/55/61/62/80/82/85/86/101/
  102/106/110/127) are each blocked-external on their T3/T4 halves with
  the CI lanes already wired (re-audited this session from their
  progress logs, not assumed).
- HM-126's install/upgrade half still rides two tagged minors (CI, per
  session 106).

## Where the next session should start

1. `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Unshallow the clone if shallow. Read this
block. There is NO in-sandbox row left: pick work only if a T3/T4
macOS host is available (the blocked-external list above) or a new
roadmap lands.
2. If hardware exists: HM-129 slice d (A4 image recipes) is the
lowest-open row half; then the HM-127 canary (beta host), then the
HM-39/40 xcodebuild captures. Everything rides existing workflows
(`.github/workflows/macos.yml`, `canary.yml`, `linux-ship-t4.yml`).
3. Session hygiene: the tree is dirty; refresh `ship.toml` (one
[[commit]] per dirty file, `base_commit` = `git rev-parse HEAD` —
12 files this time), `.github/pr-body.md`, and this file. Zip = full
tracked tree + explicit untracked enumeration (never `git ls-files
--others --exclude-standard` alone). G4/G8 standalone where the tools
fit; G2 chunked (`scripts/g2_chunks.sh` pattern) wherever the disk is
under ~4G free.

## Session one hundred eight (2026-12-21)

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

## Session one hundred thirty-two (2026-12-24) — the macOS lane

> Session one hundred thirty-two summary (the maintainer: "i need to run
> the software on both mac and linux"): the workspace now builds and
> passes its full test suite on macOS, and `ci.yml` carries a `macos` job
> running `cargo test --workspace --all-features` (green on the hosted
> runner). The fixes: rustix-only APIs given macOS paths via nix
> (`socket_peercred` → `LOCAL_PEERCRED`, `mkfifoat` → `mkfifo`); accepted
> sockets cleared of the inherited O_NONBLOCK on BSD/macOS (daemon +
> mock HTTP server); the sandbox profile made runnable on current macOS
> (`(literal "/")`, `(literal "/var")`, `(allow sysctl-read)`,
> `/private/var/select`, canonicalized root — golden refreshed); the
> swiftpm declared-path containment canonicalizes both sides; zip symlink
> records always carry 0120777; the MCP redaction/root resolution handles
> both `/var` and `/private/var` spellings; FakeDriver matches through
> the sandbox-exec wrapper; the daemon's two real-inotify pins are gated
> to Linux (as documented); SUN_LEN and cache-dir test isolation fixes.
> `smoke` also fixed: target names were extracted with their quotes and
> the nightly macOS job now checks out full history.

## Session one hundred thirty-three (2026-12-25) — the swarm lands

> Session summary (the maintainer: "continue with swarm of agents unblock
> the blockers", then "you can merge into main"): three subagent PRs merged
> after CI, plus the main-branch red that blocked all of them.

- **#141 (HM-39 settings capture)** — squash-merged `1aa228a7`. The
  pbxproj tuple pins unblock the `oracle diff --json` run: 1052 compared,
  18 matched, 1034 regressions, 32 allowlisted, coverage 1%,
  `status: partial`. The HM-39 parity gap (the 1034 regressions and the
  unseeded ratchet) stays open milestone work.
- **#142 (HM-42 A4 explicit-module cache trace)** — squash-merged
  `8ecfd204`; HM-42 is `done`.
- **#143 (HM-40 task-store argv)** — squash-merged `2b4c18f8`. The real
  Xcode 26.4 SwiftCompile argv is read from the bundle's
  `task-store.msgpack` (the argv uses `@<target>.SwiftFileList` response
  files); HM-40 stays `partial` pending an **ADR-0018 amendment** for the
  task-store capture source, which needs a human merge (C.8).
- **#144 `fix(corpus)`** — `683d3489`. Pre-existing main red:
  `xtask/tests/corpus.rs::the_checked_in_manifest_pins_the_real_swiftpm_sample`
  compares the manifest pin against `git log -1 -- examples/hello-macos`,
  and #140's source rename to `main.swift` (`06ba26d7`) left the manifest
  pinning `88569691`. Bumped the pin (with the provenance comment) —
  `cargo test -p xtask --test corpus`: 6 passed. The test is
  branch-relative by design: **any commit that touches
  `examples/hello-macos` re-bumps the pin**.

CI notes: `gates` and `smoke` passed on all three PRs; the `macos` T3 job
was still queued on the hosted runner hours after the push for #142/#143
when they merged (#141 and #144 did get it green). Local `cargo xtask
gates` on the merged main reached G3 (`cargo test --workspace --benches`)
and died with **errno 28 StorageFull** — the data volume sits at 98%
(25 GiB free) — infrastructure, not code; `cargo test --workspace
--benches` re-run exceeded 40 minutes in debug. Re-run G3 with free disk
before trusting main locally.

Next: HM-40's ADR-0018 amendment; HM-39's parity ratchet; the benchmark
numbers still need recording into `bench/ledger.jsonl` / `docs/CLAIMS.md`.

## Session one hundred thirty-four (2026-12-25) — the swarm closes five milestones

> Session summary (the maintainer: "continue with swarm of agents"): five
> subagents on the lowest-ID eligible partials; all five PRs merged after CI.

- **#145 (HM-61)** `0fc3e159` — the compile-cache remarks are the real
  diagnostic stream (`cache miss for input file '<path>'` /
  `replay output file '<path>'`), not LLVM remark YAML; the A4 T3 test
  drives the real `swiftc` driver. HM-61 → `done`.
- **#146 (HM-39)** `c7e5a3fc` — allowlist 17 → 123 host-dependent keys and a
  seeded shrink-only `tools/oracle/ratchet.json`; `oracle diff --json` exits
  0 with 840 compared / 18 matched / 822 ratcheted / 244 allowlisted / 0
  regressions / coverage 2%. HM-39 → `done` on the plan's "or the key is
  listed in the ratchet file" clause — the 2% coverage is the number to
  watch.
- **#147 (HM-106)** `fe3389e9` — the BSP server speaks sourcekit-lsp's
  dialect (`languages`, `compileProvider`, `sourceKit` data, integer
  `SourceItemKind`, `sourcekit/*` aliases) and drives a live conversation;
  HM-106 stays `partial` pending the runner's T3 execution.
- **#148 (HM-40)** `b390e9c4` — `response_files` on the captures, the
  normalizer expands `@<target>.SwiftFileList`, seeded
  `tools/argv-oracle/ratchet.json` (50 accepted divergences); HM-40 → `done`.
  The ADR-0018 amendment (task-store capture source, `response_files`,
  allowlist additions, clean-derived requirement) is recorded in the PR's
  Drift section and still needs the human merge (C.8).
- **#149 (HM-82)** `e8aeaa75` — codesign-parity `CodeResources` (`files2`
  `hash2`/`cdhash`/`requirement`, framework manifests at
  `Versions/A/_CodeSignature`) and deep-seal verification. The first CI run
  died at G6 on a broken intra-doc link (`SignError::InputsUnreadable` →
  `crate::SignError::InputsUnreadable`), fixed before merge. HM-82 → `done`.

Cleanup: the five subagent worktrees and their branches are removed (local
and origin); the remote now holds `main` and the open `renovate/configure`.

## Session one hundred thirty-five (2026-12-26) — the second swarm

> Session summary (the maintainer: "continue swarming more the fuck out of
> the project so that it's production ready and heavily tested"): seven
> subagents on the remaining eligible milestones; every PR merged.

- **#151 (HM-55)** `bbb9f11c` — the scoreboard publishes the per-project
  parity table (`xtask/src/parity.rs`, `corpus-parity-v1`), own golden +
  example; stays `partial` (the T3 corpus run of 13 external clones was not
  run — nightly-scale).
- **#155 (HM-62)** `1a42dc0a` — the real Xcode 26.4 casproxy conversation
  closed (A2/A3 T3, `4 hits / 4 cacheable` on the second clean build),
  `CASDBService.Get` reference drop fixed, daemon glue for the recorded
  wire shapes; HM-62 → `done`. Two CI reds fixed before merge: a stale
  generated `docs/site/src/versions.md` and a docs link the site could not
  resolve.
- **#153 (HM-85)** `ea2d0eaf` — the stapled ticket location recorded in
  ADR-0033 and read fail-closed (`HBR-1532`), real `xcrun stapler validate`
  in the T3 body; stays `partial` (T4 Developer ID notarization).
- **#154 (HM-101)** `587e519a` — real-`xar` TOC parsing (frame stack, `ea`,
  `<encoding>`), Linux-lane PATH/SDKSettings fixes, 25+14 unit tests, two
  new goldens, 14 fail-closed cases; stays `partial` (the Linux-host T4).
- **#156 (HM-127)** `1b344b53` — the canary lane's baseline handoff fixed
  (cache restored but nothing wrote it), fail-closed baseline/probe
  hardening, real `security --version` defect fixed; stays `partial`
  (nightly beta host).
- **#150 (HM-129)** `4aaa5d6d` — worker sandbox containment (`HBR-1918`),
  atomically written readiness (`HBR-1919`), stale readiness cleared
  (`HBR-1922`); HM-129 stays `partial`.
- **#152 (HM-106)** `11691c22` — a real sourcekit-lsp session recorded and
  replayed, canonical/symlink workspace resolution fixed, 26 unit + 12
  fail-closed tests; stays `partial` (hosted macOS nightly).

Cleanup: the seven worktrees and their branch pairs are gone; the remote
holds only `main` and the open Renovate onboarding PR.

## Session one hundred thirty-six (2026-12-26) — the third swarm

> Session summary (the maintainer: "continue swarming more the fuck out of
> the project so that it's production ready and heavily tested"): six
> subagents; every PR merged.

- **#157 (HM-101)** `03e8f9f8` — a real staging leak fixed (an
  `import_archive` finalize failure left `.staging-<digest>` behind), the
  macOS triple fixed to `arm64-apple-macos13.0` (swiftc 6.3 refuses the
  bare triple), order-independent `linux_fingerprint`, a real-`xar` T3
  body wired into `macos.yml`, deeper T1/T2/T4 coverage.
- **#158 (HM-86)** `1e4dbc89` — the flat pkg now passes real macOS
  `pkgutil --check-signature` and `installer` (member blobs copied into the
  rebuilt heap, modern `<x-signature style="CMS">` shape, `odc` cpio
  payload, component `PackageInfo`); A2's trusted-container install stays
  credential-gated (T4).
- **#160 (HM-102)** `755a31f8` — the T4 host halves split by
  `cfg(target_os)` so the Linux step can no longer clobber the macOS
  reference digest; the real Linux probe recorded verbatim
  (`HBR-2608`: the Linux Swift toolchain lacks the Darwin platform support
  files; lld also rejects the SDK's `arm64e-ios` stubs without an OS
  version).
- **#161 (HM-106)** `50d2aa1b` — HM-106 → `done`: the live sourcekit-lsp
  T3 proof on the real toolchain, discovery files land on startup without
  clobbering client-owned files, `.cxx` added to the compdb languages.
- **#162 (HM-55)** `6a5cf72c` — the real A4 T3 corpus run on this host
  (release build + 13 external clones at pinned SHAs + double verify,
  516 s) reproduced 2 of 13 external projects (`afnetworking`,
  `sdwebimage`) plus `hello-macos`; A4 needs ≥ 3, so the gate is RED and
  HM-55 stays `partial`. Six corpus-exposed gaps fixed with pins (output
  parent dirs, `CLANG_ENABLE_OBJC_ARC`, `headerSearchPath`, `-package-name`,
  link-hit `build/bin`, Progress log).
- **#163 (HM-129 slice h)** `9e9974ab` — input-tree symlink
  materialization with `HBR-1918` containment, directory outputs as REAPI
  `Tree`s, `output_directories` reported; real macOS T3 proof. (Its first
  PR, #159, produced zero workflow runs — a conflicting PR gets no
  `pull_request` run at all — and was re-opened on a merged branch.)

Cleanup: all worktrees and branch pairs removed; the remote holds only
`main` and the open Renovate onboarding PR.

## Session one hundred thirty-seven (2026-12-26) — manual: the Swift 6 dump shapes

> Session summary (the maintainer: "swarm of agents never start, cancel and
> do things manually yourself"): the fourth wave's subagents never left the
> worker queue (0 turns for 80+ minutes), so the work was done inline.

- **#164** `77a6a267` — `fix(swiftpm)`: the `dump-package` fallback now
  decodes what Swift 6.3 / Xcode 26.4 prints (positional target-dependency
  arrays, `sourceControl`/`fileSystem` wrapped package dependencies, range
  objects, `{"copy": {}}` rules, the `regular` target type); the resolve
  lane falls back to a blobless dependency mirror under
  `.hobereau/deps/<identity>` when the package root cannot `git show` a
  remote revision. Verified against `apple/swift-nio` at its pinned SHA:
  the manifest parses and lowers (60 targets) where it failed `HBR-0505`.
- Next corpus blocker, reproduced: candidate manifests such as
  `swift-atomics` 1.1.0 are imperative (`var`), outside the declarative
  subset, so the solver cannot read their requirements. HM-55 stays
  `partial` at 2 of 13.
- Tests: `cargo test -p hbr-swiftpm` 14 suites green, pedantic clippy,
  rustfmt and rustdoc clean; CI green on every check including `macos`.

- **#165** `7d4b7bb7` — `fix(swiftpm)`: imperative candidate manifests now
  evaluate through the dump fallback; a candidate needing a newer
  `swift-tools-version` than the host is dropped instead of failing the
  solve; test targets default to `Tests/<name>`; the clang argv carries
  `-D__APPLE_USE_RFC_3542=1` (the hm43 golden was updated through
  `HBR_UPDATE_GOLDENS=1`). `hobereau resolve` over `apple/swift-nio` now
  writes `Package.resolved` and `hobereau verify` compiles through the C
  targets. Next gap: test targets import `XCTest` and need the framework
  search path. R0 count unchanged (2 of 13).

- **#166** `f3faf3bb` — `fix(compile)`: a `TestBundle` target now carries the
  XCTest search paths Xcode composes (`<platform>/Developer/usr/lib` for
  the swiftmodule, `<platform>/Developer/Library/Frameworks`); `hobereau
  verify` over swift-nio resolves `import XCTest` and stops later at
  `no such module 'DequeModule'` — the CLI never fetches or builds external
  package dependencies, which is the next milestone-scale gap (HM-50/51
  own the fetch lane, nothing in the pipeline consumes it yet).

## Session one hundred thirty-eight (2026-12-27) — external deps and the xcodeproj frontier

> Session summary (the maintainer: "oui fais le chantier suivant avec des
> swarms d'agents"): two subagents ran (the queue had capacity again) and
> both PRs merged.

- **#167** `9325b042` — the `xcodeproj` project frontier: a root
  `.xcodeproj` (no `Package.swift`) loads through the real
  `hbr-pbxproj` → `hbr-model` stack and `verify`/`build`/`plan`/`list`/
  `show-settings` consume it; `HBR-0935` for an ambiguous or unreadable
  frontier. Real macOS proof on a scratch `.xcodeproj` app. Corpus probe:
  `iina`/`meshtastic-apple` stop at array-valued pbxproj settings
  (`HBR-0407`), `wikipedia-ios`/`icecubes-app` at xcconfig paths,
  `visionos-30days` has no root-level `.xcodeproj`.
- **#168** `bb6491c9` — external `SwiftPM` package dependency builds:
  pinned remote deps resolve into `.hobereau/deps/<identity>`, their
  targets lower and build before the root targets, product edges rewrite
  to provider-target edges, module and transitive C include paths reach
  dependents; fail-closed on unpinned deps, unprovided products and target
  name collisions. `verify` over swift-nio now compiles all 72 actions and
  stops at the link step (no Swift runtime search path / `-lSystem
  -lobjc` in the link request) — the next blocker.
- Merge conflict between the two in `hm55_pins.rs` and the HM-55 log
  resolved by hand; `api-snapshot` and `docs-site` regenerated for the new
  public items.

CI note: the hosted `macos` job is routinely left queued forever; from this
session on the merge criterion is the Linux gate set (gates, smoke,
api-gate, docs-site, …), not the macOS job.

## Session one hundred thirty-nine (2026-12-27) — three more slices, the link lane lands

> Session summary (the maintainer: "ok continue avec des swarms d'agents"):
> three subagents, three PRs, all merged on the Linux gates.

- **#169** `ca25c626` — pbxproj array-valued build settings (string
  entries space-joined) and an absent base `.xcconfig` contributing no
  entries, matching Xcode 26.4. Corpus movement: `iina` → non-hermetic
  absolute framework path, `meshtastic-apple` → unknown
  `com.apple.product-type.bundle.ui-testing`, `icecubes-app` → build file
  without a `fileRef`, `wikipedia-ios` → sourceTree `..` escape.
- **#170** `fd99de0c` — the Swift link lane: `-L <toolchain>/usr/lib/swift/<subdir>`
  and `-L <sdk>/usr/lib/swift` pairs (dropped from the key argv),
  `-lSystem`/`-lobjc`, and a synthesized `<package>.<target>` bundle id for
  manifest-less SwiftPM packages. **`hobereau verify` over swift-nio now
  exits 0 with `reproducible: true`** — 72 compile actions, 15 executables
  linked and bundled, identical digests across both roots. External R0
  count is now 3 of 13 (afnetworking, sdwebimage, swift-nio).
- **#171** `f86f2967` — Swift 6.3 `dump-package` platform/`swiftLanguageVersions`
  decoding, local `.package(path:)` dependencies, directory resources,
  target `exclude:`/`sources:`, synthesized C module maps for Swift-imported
  C targets, `-fmodule-name`, clang `-F` from `FRAMEWORK_SEARCH_PATHS`.
  Sentry reaches 365 actions then stops at the missing Swift→ObjC interface
  header; see the PR for the remaining per-entry verdicts.
- Conflicts between the three in `project.rs`, `dump.rs`, both `hm55_pins.rs`
  and the HM-55 log were resolved by hand; clippy/fmt/tests/api-gate/
  docs-site green locally before push.

A4's corpus pin still needs the hosted macOS lane (never provisioned), so
HM-55 stays `partial`; the three-project R0 evidence is local.

## Session one hundred forty (2026-12-27) — the massive swarm: benchmarks recorded, HM-101 closed

> Session summary (the maintainer: "ok tu peux continuer avec un swarm
> massif d'agent local pour que le projet marche vraiment et au fait on a
> des benchs comparatives déjà ?"): six PRs merged, the comparison harness
> checked in, HM-101 done.

- **#172** `a71dccfb` — the head-to-head comparison harness
  (`bench/compare/gen_corpus.py`, `run_matrix.py`) and the 2026-12-24
  medians recorded as 15 ledger rows + 15 CLAIMS rows (clean 12.36 s vs
  swift 10.55 s vs xcodebuild 15.47 s; no-op 0.03 / 0.78 / 2.71 s;
  body-edit 0.57 / 0.86 / 2.78 s; interface-edit 0.73 / 1.06 / 3.40 s;
  link-only 0.03 / 0.71 / 1.64 s — corpus of 24 modules, Apple M4).
- **#173** `34344826` — verify scratch locked (`verify.lock`), concurrent
  verifies over one cache serialize instead of clobbering.
- **#174** `67fb1223` — pbxproj: `ui-testing` product alias, build file
  with `productRef` and no `fileRef`, lexical `..` normalisation,
  `PBXVariantGroup` refs; `iina`'s absolute framework path stays
  fail-closed `HBR-0421`.
- **#175** `0fd9bc47` — the Swift target's ObjC interface header module map
  is emitted for its ObjC consumers; Sentry compiles 333 of 365 actions.
- **#176** `2cc50e4a` — SwiftPM-faithful pruning of platform-unused
  dependencies (the `opencombine` wall), plus null `swiftLanguageVersions`,
  `{"plugin": null}`, 3-part deployment versions, `Plugins/<name>` paths.
- **#177** `d9bfa17d` — **HM-101 → `done`**: the Linux-host cross-compile
  carries the Darwin Swift resource root (`-resource-dir`) and `-use-ld=lld`
  (`HBR-2609` fail-closed on an unusable root); the Linux T4 pin passed for
  real in Docker (`swift:6.3.3-noble`, Ubuntu LLD 18.1.3, iPhoneOS 26.4
  SDK): a real arm64 Mach-O executable landed.

Merge conflicts in `milestones/HM-55.md` and the `hm55_pins.rs` suites were
resolved by hand three times as PRs landed on each other.

## Session one hundred forty-one (2026-12-28) — the sixth wave

> Session summary (the maintainer: "ok continue avec massive swarm
> d'agent local et cleanup les stales worktree"): six subagents, five PRs
> merged, the corpus count re-measured.

- **#182** `f6bf4f0a` — `ENABLE_TESTING_SEARCH_PATHS` lowered onto every
  SwiftPM target (verified against Swift Build's own PIF builder: the
  XCTest search paths are project-wide, not test-bundle-only). Sentry now
  compiles 334 of 364 actions and stops at the C-family resource bundle
  accessor (`resource_bundle_accessor.h`).
- **#181** `a6615dc8` — transitively pinned packages load into the plan
  (`resolve_transitive_checkouts` through the same pin gate). The
  `composable-architecture` `opencombine` wall is gone; next stop is a
  Swift Testing `_Test` type gap in `xctest-dynamic-overlay`.
- **#179** `45c2a180` — `/System/Library/{,Private}Frameworks` paths
  resolve to `@sdk/…` under any sourceTree (iina: `list` succeeds, 4
  targets, 210 sources); a hand-authored non-24-hex object id fails
  closed with a message naming the rule (wikipedia-ios).
- **#178** `52db44d4` — HM-102 A1 re-run on Linux in Docker: the pipeline
  completes but the measured pre-signature digests differ (Linux
  `0d06a4a8…` vs macOS `c93486c6…`); `require_identity` refuses
  `HBR-1530` as designed, so A1 stays unmet (compiler/linker lineage).
  Two real fixes rode along: the pre-signature digest is now taken before
  the seal, and the T4 helper no longer drops its TempDir early.
- **#180** `aa7955bf` — HM-129 slice i: `hobereau-worker` serves REAPI
  `GetCapabilities`/`Execute`/`WaitExecution` over a real gRPC endpoint
  with a `--listen` address; T4 image execution stays open.

Worktrees and branches cleaned as each PR merged; only the corpus-run
agent's worktree is expected to outlive this block.

- **#183** `593a9c01` — the corpus runner now runs `hobereau resolve` over
  cloned SwiftPM entries before the hermetic verify (fresh clones carry no
  `Package.resolved`) and carries a failed solve's stderr tail in the
  evidence. The real A4 run on this machine: 14 entries, `hello-macos`,
  `swift-nio` (1109 s, 15 targets) and `sdwebimage` reproduce R0 → 2 of 13
  external (the run's own pre-fix count was 1), A4 stays RED.
- **#184** / **#185** — the Progress-log lines the agents left in their PR
  bodies folded into `milestones/HM-55.md` and `milestones/HM-102.md`.

## Session one hundred forty-two (2026-12-28) — the seventh wave

> Session summary (the maintainer: "continue avec swarm d'agents"): five
> subagents, five PRs merged after the restart.

- **#186** `1552df29` — HM-129 slice j: the worker serves `ActionCache` and
  `Execute` honours it (`cached_result`, `skip_cache_lookup`).
- **#187** `2c267b5e` — in-package SwiftPM source directory links are
  followed (`SymlinkPolicy::FollowWithin`); the real `_Test` blocker was a
  dropped symlinked source, not a Testing search path.
- **#188** `0bc92593` — `$MACRO` expansion with the probed SDK version
  builtins; iina's `SWIFT_ACTIVE_COMPILATION_CONDITIONS` expands.
- **#189** `4a89e555` — SwiftPM's Objective-C `resource_bundle_accessor`
  generated and pre-included; Sentry reaches 340 of 369 actions.
- **#190** `9dd56139` — remote `binaryTarget` through the checksum lane
  (xcframework validation, `HBR-0529`); sparkle verifies.
- **#191** — HM-55 Progress-log fold.

## Session one hundred forty-three (2026-12-29) — the eighth and ninth waves

- **#192** — `hbr-model` seeds xcodebuild's system-directory builtins
  (`SYSTEM_LIBRARY_DIR`, `PROJECT_DIR`, 11 siblings); iina's
  `FRAMEWORK_SEARCH_PATHS` expands. Next iina gap:
  `GCC_WARN_ABOUT_RETURN_TYPE=YES_ERROR`.
- **#193** — swiftc forwards a Swift target's `GCC_PREPROCESSOR_DEFINITIONS`
  to the Clang importer (`-Xcc -D`); sentry-cocoa's `test_fileManager` error is
  gone.
- **#196** — `.docc` bundles are ignored documentation (SwiftPM
  `FileRuleDescription.docc`); composable-architecture advances to the
  `ComposableArchitectureMacros` compiler-plugin gap.
- **#194** — fuzz soak (15 targets, 120 s each) found a UTF-8 byte-boundary
  panic in `hbr-xcconfig`'s `LineCursor`; fixed, regression test and corpus
  seed added.
- **#197** — security audit pass across ~20 parsers/decoders: 16 MiB input
  caps, depth-64/128 recursion caps, a zstd and an xz bomb bounded, a cpio
  4 GiB preallocation removed, and a `hbr-sign` out-of-range panic typed.
- **#195** — CHANGELOG for 0.1.0, README quickstart verified from a clean
  clone, `#![deny(missing_docs)]` on `hbr-plugin-sdk`, two G2 flakes fixed.

The hosted `macos-corpus` workflow fails on the runner's Xcode 26.6 SDK where
the checked-in oracle captures are Xcode 26.4 — an environment mismatch, not a
code failure.

## Session one hundred forty-four (2026-12-30) — waves 10 to 13

- **v0.1.0 tag cut** on 47f56552. release.yml: both Linux targets and the
  reproducibility job succeeded; the hosted macOS runners never provision the
  two darwin jobs (same infrastructure limit as `macos-corpus`).
- **HM-55 → done** on the local A4 corpus result: 4 of 13 external projects
  reproduce R0 (swift-nio, sentry-cocoa, sdwebimage, sparkle).
- **Property tests** added for the DAG wave order and cycle detection (all
  65,536 four-node digraphs plus random graphs), ActionKey input purity, and
  settings-expansion totality/chunk determinism — no defect exposed.
- **Fuzz soak round 2** (21 targets): a cpio non-ASCII header-field
  char-boundary panic fixed in `hbr-sdk`.
- **Security audit round 2**: the last four unbounded JSON readers capped.
