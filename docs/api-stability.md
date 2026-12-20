# API and schema stability (HM-125)

The v0.9 quality row: freeze what users and integrators depend on.

## What froze at v0.9 (this milestone)

- **Schema v1 goldens**: `docs/contracts/schemas/` carries the frozen
  documents — the journal event envelope, the plan dump
  (`hobereau-plan-v1`), the doctor report (`hobereau-doctor-v1`), the
  settings document (`show-settings-v1`), the test report
  (`hobereau-test-run-v1`) and the MCP tool specs
  (`hobereau-mcp-tools-v1`). The HM-125 pin test parses every golden
  through the current readers, so a schema change that would strand a
  later reader fails the suite. New fields ride additively (the
  tolerant-reader contract); a removal or renumber is a schema-version
  bump, never an edit of a frozen golden.
- **The unstable tier**: experimental surfaces are reachable only
  behind the gates — `hobereau --unstable <feature>` (repeatable) or
  the `[unstable] features` table in `hobereau.toml` — and
  `hobereau unstable list` names the registry with each feature's gate
  state (`hobereau-unstable-list-v1`). An ungated use refuses typed
  (`HBR-0934`). The first registered feature is `remote-cache` (the
  REAPI remote cache tier behind `cache prefetch --remote`).
- **The embedding API**: `hbr_cli::pipeline::Pipeline` +
  `pipeline::build` build the fixture app with zero CLI use
  (`examples/embed_engine.rs`); the library facade is a supported
  surface from v0.9.

## The public-API policy (the A1 half)

- **Published crates**: `hbr-cli` (the CLI + library facade) and
  `hbr-plugin-sdk` (the plugin SDK) are the published surface; the
  other workspace crates are implementation crates until a milestone
  names them published.
- **MSRV**: Rust 1.99.1 (`rust-toolchain.toml` is the contract; G7
  enforces it).
- **Semver gate (G8)**: the public API of every published crate is
  snapshotted (`cargo public-api`, nightly rustdoc JSON) and
  `cargo-semver-checks` passes against the previous release. The tools
  are CI-side installs (see `.github/workflows`); `cargo xtask gates`
  reports G8 as not-run when the tools are absent rather than faking a
  pass. The snapshot lands under `docs/api-snapshots/` when the gate
  first runs on CI; until then the milestone's A1 pin stays open.
- **non_exhaustive policy**: public enums that integrators match on
  (error enums, report kinds) grow `#[non_exhaustive]` when the crate
  publishes; within this milestone the rule is recorded here and
  applied crate by crate as each publishes.
- **Deprecation policy**: a published item is removable only in a
  major version; deprecations carry a `#[deprecated(note = "…")]`
  naming the replacement, and the did-you-mean layer suggests it.
