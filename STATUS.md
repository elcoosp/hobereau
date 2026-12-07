# STATUS.md — hobereau handoff (session of 2026-12-07, third session)

## What was completed this session

One milestone, green end-to-end, tree left dirty on `feat/graph-ready-queue-scheduler`
(no commits; `ship.toml` at the repo root carries the one-commit-per-file plan):

- **HM-13 — hbr-graph II: scheduler, cache short-circuit, cancellation,
  jobserver** (was `partial`: the HM-12 interim executor was the archived
  v1 §5.3 topological-waves scheduler). Rebuilt to the v2 A.6 contract, no
  shims:
  - Ready-queue scheduler replaces waves (`crates/hbr-graph/src/schedule.rs`
    rewritten): dependents start as soon as their last dependency succeeds;
    `jobs` bounds concurrency across the whole run (A3); priority =
    critical path (longest downstream `cost_hint` chain), ties by smallest
    id; `--jobs 1` deterministic; new public `Scheduler::dry_schedule()`
    (planning pass, no execution). `RunReport` gained `cancelled` and
    `is_success()` now fails on cancellations. Diagnostics in the report
    are completion-ordered (was wave-then-id) — `dry_schedule` is the
    deterministic order of record.
  - `CacheProvider` trait (`src/cache.rs`): `lookup`/`materialize`/`store`.
    `Scheduler::new` takes `Arc<dyn CacheProvider>` instead of
    `Arc<CasStore>`. `CasCache` = HM-10 blob store (`clone_out`
    materialization to `<scratch>/<build>/<key-hex>`) + HM-10 `ActionCache`
    (tree manifests preferred when present; HM-14 makes two-level lookup
    primary). A cache hit now materializes outputs, not just journal lines.
  - `CancelToken` (`src/cancel.rs`): flag + live process-group registry;
    actions register spawned children via `ExecCtx.cancel.register_group`;
    `cancel()` sweeps `SIGKILL` through the new public
    `hbr_exec::kill_process_group` (single sanctioned kill site; re-exported
    from hbr-exec). A4 measured: child group dead well inside one second.
  - GNU jobserver, fifo style (`src/jobserver.rs`): real named FIFO
    (`rustix::fs::mkfifoat`, `rustix` fs feature — approved list ADR-0005),
    `jobs - 1` tokens, owner implicit slot shared by all clients of the
    owner process, `--jobserver-auth=fifo:<path>`, `TokenSource` impl wired
    through `RealDriver::with_token_source`, abort-only `wake_all`. Child
    fd inheritance is NOT wired (needs hbr-exec spawn plumbing; documented).
  - `FailurePolicy::{KeepGoing, FailFast}` (default keep-going = A2
    semantics); `ExecCtx` carries `driver`/`sink`/`cancel` (HM-13 scope);
    the scheduler creates `<scratch-root>/<build-id>` per A.11.
  - Registry: `HBR-0206` jobserver_io, `HBR-0207` scratch_io appended to
    the graph block; `cargo xtask codegen` regenerated `codes.rs`
    (104 constants). Graph `GraphError` gained `Jobserver`/`Scratch`
    variants mapped via `diagnostic()`.
  - Pins A1-A4 quoted verbatim in `crates/hbr-graph/tests/hm13_pins.rs`
    (15 tests: pins + provider round trip, fail-fast/keep-going,
    jobserver budget/wake/auth/RealDriver bracketing, dry-schedule
    determinism, ExecCtx contract, report shape). Example deliverable
    `crates/hbr-graph/examples/graph_run.rs`; `graph_diamond.rs` moved to
    the provider seam. Bench group `graph_schedule_hm13`:
    `run_512_noop_jobs4` ≈ 283 µs/no-op action (145.15 ms / 512,
    spawn_blocking incl.), `dry_schedule_100k` ≈ 2.9 µs/node (285.5 ms).
  - Consumers rewired: hbr-cli `pipeline.rs` (schedules via `CasCache`,
    verify ctx carries driver/sink/cancel + local no-op sink),
    hbr-compile example + shared test ctx, graph tests/benches/examples.
- Milestone deliverable updated per C.1: `milestones/HM-13.md` status →
  done + progress-log line. HM-07..HM-10 front matter still says `todo`
  (done in code) — reported drift, untouched per C.8.

## Architectural decisions made

- No compat shim: the waves scheduler is deleted, not bridged; the A2
  "failed action cancels downstream" semantics live in keep-going default.
- `CacheProvider` is the seam; HM-14's two-level lookup plugs into it
  without touching the scheduler. Manifest replay preferred over blob copy
  when a manifest exists.
- Killing stays in hbr-exec (`kill_process_group`) — the scheduler never
  signals processes directly (single-spawn-site invariant A1 preserved).
- One jobserver per build; the owner implicit slot is shared by all
  clients of the owner process (GNU make semantics); `wake_all` is
  abort-only (budget inflation acceptable only when giving up).
- Cancellation classification: a Failed verdict completing while the token
  is cancelled counts as `cancelled`, not `failed`; a pure-compute action
  finishing Ok under fail-fast counts as `ran` (it really ran).
- Fail-fast cannot interrupt pure-compute actions (no child to kill) — it
  guarantees no new starts + kills registered groups; documented.

## Gate state (verified this session)

`cargo fmt --all --check` PASS; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors/0 warnings;
allow/expect/cfg_attr grep over crates/ + xtask/ = 0 hits; `cargo test
--workspace --all-features --no-fail-fast` 30 suites ok / 0 failed;
`cargo test --workspace --benches` exit 0; `cargo bench -p hbr-graph`
numbers above. Build env: rustup toolchain 1.99.1 installed this session
(sandbox was recycled without Rust); export `CARGO_INCREMENTAL=0
CARGO_PROFILE_DEV_DEBUG=0`. Gotchas: (1) tokio tasks must always send
their completion — a panic between spawn and send would hang the run loop
(currently guaranteed by construction: execute() catches the
spawn_blocking JoinError; keep this invariant); (2) tests that read a
journal must close() it first (unchanged from last session); (3) the
scheduler creates the per-build scratch dir — callers only need
`<cache>/tmp`.

## Explicitly left undone (next milestones)

- **HM-14 (hbr-graph III: two-level keys + discovered inputs) is next** —
  size M, sliceable a/b/c: phase-1 pre-key over declared inputs, depfile
  parser (make syntax, token rewriting, `--paranoid`), manifest storage
  with bounded LRU, pins A1-A4 in a `tests/hm14_pins.rs`, example
  `examples/depfile_manifest.rs`. All deps (HM-13, HM-10, HM-04) done in
  code. Read `milestones/HM-14.md` first.
- HM-15 (early cutoff, persistent state) after HM-14.
- HM-16 is `partial` with drift: probe/fingerprint/doctor code exists but
  its tests pin "HM-06 A1/A2" ids (wrong milestone) and the named example
  `examples/probe_fake.rs` is missing; next session should re-pin and
  complete or mark stale-plan.
- HM-07..HM-10 milestone front matter still says `todo` (code done) —
  stale-plan drift reported, untouched (C.8: plan changes only through a
  docs milestone).
- Jobserver child-tool fd inheritance (`--jobserver-auth` actually
  inherited by spawned make) — needs hbr-exec spawn plumbing (fd keep-open
  + CLOEXEC handling), candidate slice for the HM-24+ toolchain work.
- Bounded journal backpressure still deferred (HM-13 candidate that was
  not needed: the unbounded MPSC + drain-on-drop held).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-14.md`, then `crates/hbr-graph/src/cache.rs` (the
   `CacheProvider` seam you will extend) and
   `crates/hbr-cas/src/cache.rs` (`ActionCache`/`OutputManifest` — the
   manifest side of the two-level lookup). `crates/hbr-fs/src/stat_cache.rs`
   is the phase-2 verifier.
2. First micro-step (TDD red): create `crates/hbr-graph/tests/hm14_pins.rs`
   quoting HM-14's A1-A4 verbatim; `cargo test -p hbr-graph` must fail
   before any two-level code lands. The depfile parser belongs in
   hbr-graph (token rewriting uses `hbr-fs::PathToken`; keys via
   `hbr-cas::KeyBuilder`).
3. Extend `CacheProvider` with the manifest level rather than adding
   scheduler call sites; keep `CasCache` the only production impl so the
   HM-13 pin tests keep passing unchanged.
4. Registry codes for HM-14 belong in the cas/graph blocks (HBR-0108+ /
   HBR-0208+); run `cargo xtask codegen` after any `registry.toml` append.
5. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, `cargo doc
   --workspace --no-deps` (0 warnings), and every touched example run once.
6. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per dirty
   file, `base_commit` = `git rev-parse HEAD`), `.github/pr-body.md`, and
   this file. Tests that read journals must close them first; jobservers
   and journals live under per-build scratch dirs the scheduler creates.
