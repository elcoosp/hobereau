# STATUS.md — hobereau handoff (session of 2026-12-08, eighth session)

> Session eight summary: **HM-22 shipped** (hbr-swiftpm II: Package.resolved
> v1/v2/v3, git fetch through the ToolDriver seam, lock policy — green
> end-to-end, tree left dirty, no commits). The session first verified the
> session-seven→eight handoff: **HM-21 (hbr-swiftpm I) was already done in
> code** by the swiftpm commits after `0f8d246` (pin tests `a1/a2/a3/a4`
> in `tests/hm21_pins.rs`, examples `spm_parse`/`spm_lower`, the load
> bench) — its milestone front matter still says `todo` (drift untouched
> per C.8; `status.md` had not been refreshed after that session, which
> this file fixes). Registry now 130 constants (HBR-0508..0512 added).
> Next milestone: **HM-23 (hbr-swiftpm III: lowering into the model;
> depends HM-22 + HM-19 + HM-20, all done in code)** — same lane, no
> blockers. `ship validate` must be run on the dirty tree.

## What was completed this session

One milestone, full TDD per pin, all gates green, tree dirty:

- **HM-22 — hbr-swiftpm II: Package.resolved, fetch, lock policy** (was
  `missing`: the v1-era `resolved.rs` parsed only v1/v2 object-state
  pins, and no fetch/resolution seam existed):
  - `crates/hbr-swiftpm/src/resolved.rs`: one model for all three schema
    generations (`ResolvedVersion` V1/V2/V3, `PinKind`
    remoteSourceControl/localSourceControl/registry; `Pin` gained `kind`
    and `branch`; `PackageResolved` gained `version` and
    `origin_hash`). Shapes mirror SwiftPM
    `Sources/PackageGraph/ResolvedPackagesStore.swift` (fetched from
    source); the pin `state` parses the canonical object **and** the
    array-of-one form real-world writers emit; unknown versions/kinds,
    duplicate identities, empty state arrays fail closed `HBR-0503`.
    v1 identities lowercase the legacy `package` name like SwiftPM.
  - `origin_hash(manifests, dependency_locations)`: the SwiftPM
    `computeResolvedFileOriginHash` recipe (SHA-256 over concatenated
    root manifest texts, then root dependency location strings —
    verified against `Sources/Workspace/Workspace+Dependencies.swift`
    on `main`). `PackageResolved::check_origin_hash` warns (HBR-0512,
    severity Warning) on mismatch, stays silent when the file carries no
    hash (v1/v2) or the hashes match.
  - `crates/hbr-swiftpm/src/fetch.rs` (new): `resolve_checkouts` —
    local path dependencies pass through without a pin (scope); remote
    dependencies resolve identity → pin (identity or URL lookup); no
    pin, no revision, or version-only pin → fail closed `HBR-0508`
    before any subprocess (A2), remediation names `hobereau resolve`;
    registry-backed pins → `HBR-0509` (HM-51 fence). Fetch = real git
    argv (`clone --no-checkout` / `fetch --force` / `checkout --detach
    --force <rev>` / `rev-parse HEAD`) through `hbr_exec::ToolDriver`
    with the §A.6-scrubbed env (the child env keys are exactly PATH,
    the redirected TMPDIR, LANG and ZERO_AR_DATE), tagged
    `swiftpm-fetch`, into `<cache>/repos/<identity>`; the checkout is
    verified against the pin (A1, mismatch → `HBR-0511`); a
    (url, revision) checkout already in the `CheckoutLedger` (BLAKE3
    digest key, the CAS hand-off seam) skips the fetch with zero
    subprocess calls (A3). Clone failure → `HBR-0510`.
  - Pins A1–A4 verbatim in `tests/hm22_pins.rs` (13 tests; the file
    states A4's schema-pins plus the state-leniency, registry-fence,
    branch-pin, local-dep, fetch-failure and origin-hash behaviors).
  - `examples/spm_fetch.rs` (runnable, scripted git fake); benches
    `swiftpm_resolve/resolve_two_deps_second_hit` ≈ 458 ns,
    `swiftpm_resolve/origin_hash_manifest_recipe` ≈ 951 ns.
  - Registry: HBR-0508..0512 appended to the 05xx block; `cargo xtask
    codegen` → 130 constants; block order ascending.
- HM-21 verification (starting scoreboard): all four pins have tests on
  the real seams (FakeDriver via hbr-fixtures; the declarative path
  asserts zero subprocess calls; the proptest pins A4 totality).

## Architectural decisions made

- The ledger (`CheckoutLedger`) is a per-process memo keyed by
  (identity → url, revision, BLAKE3 digest, path) — the same CAS
  hand-off pattern as `DumpCache` (HM-30's store takes over persistence
  without an interface change). Disk truth stays with git itself: every
  fresh checkout is `rev-parse`-verified against the pin.
- `sha2` (already on the approved list for SHA formats) was added to
  hbr-swiftpm solely for the v3 `originHash` recipe; justified in the
  crate manifest comment and the PR body.
- The version-only pin (state has a version but no revision) fails
  closed as `HBR-0508`: honoring it needs version→revision resolution,
  which is HM-51's fence. A branch pin carrying a revision is honored
  by that revision.
- Registry remediation texts for existing codes were left untouched
  (append-only discipline): `HBR-0503`'s text still says "v1 object.pins
  or v2 pins JSON schema" although v3 now parses — flagged as drift for
  a docs milestone. The new `HBR-0508` (resolution seam) coexists with
  the v1-era `HBR-0502` (lowering seam) instead of editing 0502's text
  to name `hobereau resolve`.

## Gate state (verified this session)

`cargo fmt --all --check` clean; `cargo clippy --workspace --all-targets
--all-features -- -D warnings -W clippy::pedantic` 0 errors; allow/expect
grep over crates/ xtask/ tests/ benches/ examples/ = 0;
`cargo test --workspace --all-features` 642 passed / 0 failed;
`cargo test --workspace --benches` 202 targets ok; `cargo test
--workspace --all-features r0` 1 passed / 0 failed;
`RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` clean;
`cargo xtask docs-check` 129/129; **G7 MSRV `cargo +1.90 check
--workspace --all-targets` exit 0** (toolchain installed this session).
**G4 `cargo deny` NOT run** (cargo-deny not installed in the sandbox;
sha2 is already vendored for hbr-sign, no new external dependency was
introduced). All three hbr-swiftpm examples run (exit 0). Build env:
rustup/rustc 1.99.1 installed this session; export
`PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0`.
Gotchas: (1) `clippy::too_many_lines` bites `diagnostic()`-style
mega-matches and `main()` demos — extract per-milestone helpers; (2)
`clippy::pedantic` wants backticks around `SwiftPM`/`ToolDriver` in
rustdoc (including `//!` test-file headers); (3) blake3 streaming uses
`hasher.finalize().to_hex()`, not `hasher.to_hex()`; (4) `str::as_str`
on `&String` mapped through `map_or` hits the unstable `str_as_str` —
use `as_ref()`/closures over references; (5) registry entries must stay
globally ascending — 0508..0512 are taken, next swiftpm codes start at
0513.

## Explicitly left undone (next milestones)

- **HM-23 (hbr-swiftpm III: lowering into the model, size L) is next
  and eligible** — depends HM-22 (done this session), HM-19 and HM-20
  (done in code). Read `milestones/HM-23.md` fully, then inventory
  `crates/hbr-swiftpm/src/lower.rs` (the v2-era lowering) against its
  pins before writing the red tests.
- HM-24 (hbr-compile I) needs HM-14+HM-17+HM-19+HM-09 — all done in
  code; it is the next eligible milestone after the swiftpm lane if
  HM-23 is sliced across sessions.
- `cargo deny` not run this session (tool unavailable in sandbox).
- Milestone front-matter drift untouched per C.8: HM-07..HM-10, HM-19,
  HM-20, HM-21, HM-22 say `todo` but are implemented (this file is the
  evidence; a docs milestone or the human merge step marks them).
- The registry remediation text of `HBR-0503` predates v3 support
  (append-only; needs a docs milestone).

## Where the next session should start

1. Set `export PATH="$HOME/.cargo/bin:$PATH" CARGO_INCREMENTAL=0
   CARGO_PROFILE_DEV_DEBUG=0`. Read `ROADMAP.md` Part C, then
   `milestones/HM-23.md` fully, then `crates/hbr-swiftpm/src/lower.rs`
   and `crates/hbr-model/src/` (workspace/project/target/settings) —
   inventory what the current lowering does vs HM-23's pins
   (quote each pin verbatim and mark done/partial/missing first).
2. First micro-step (TDD red): create
   `crates/hbr-swiftpm/tests/hm23_pins.rs` quoting HM-23's pins; the
   not-yet-implemented ones must fail before any change lands.
3. Registry: next swiftpm codes start at HBR-0513 (verify with `grep -c
   '\[\[diag\]\]' crates/hbr-diag/registry.toml` = 130).
4. Gates before handoff: fmt, clippy pedantic (`-D warnings -W
   clippy::pedantic`), `cargo test --workspace --all-features`,
   `cargo test --workspace --benches`, the allow/expect grep, the
   `-D warnings` doc build, `cargo +1.90 check --workspace
   --all-targets`, `cargo xtask docs-check`, run every touched example
   once. Leave the tree dirty; refresh `ship.toml` (one [[commit]] per
   dirty file, `base_commit` = `git rev-parse HEAD`),
   `.github/pr-body.md`, and this file. Zip = full tracked tree +
   explicit untracked enumeration (never
   `git ls-files --others --exclude-standard` alone).
