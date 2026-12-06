# Contributing to hobereau

hobereau is a hermetic, content-addressed build orchestrator for Apple
platforms. Development happens in milestone slices driven by
[`ROADMAP.md`](ROADMAP.md); every session lands one milestone (or one slice of
one milestone) with the tree green.

## Setup

The workspace is pinned to Rust 1.99.1 via `rust-toolchain.toml`
(`rustup` installs it automatically). The full test suite runs on Linux
without Xcode: integration tests drive fake tools only; real-toolchain corpus
tests are `#[ignore]` + feature-gated and never required.

```sh
cargo build --workspace
cargo test --workspace --all-features
cargo test --workspace --benches
cargo xtask gates   # G0-G7, exactly what CI runs, stops at first failure
```

## Milestone workflow

1. Pick the lowest-ID eligible milestone (see [`AGENTS.md`](AGENTS.md)).
2. Quote every acceptance pin verbatim in a comment above the test that
   encodes it.
3. One red→green cycle per milestone: failing tests first, then
   implementation, then bench/example when the milestone names them.
4. Record the milestone in its Progress log and describe plan-vs-code drift
   in the PR body — never silently reconcile the plan.

## Conventions

- Conventional Commits; scopes are crate names without the `hbr-` prefix.
- Diagnostics: append-only registry (`crates/hbr-diag/registry.toml`), typed
  error enums mapping into `Diagnostic`, remediation with no absolute paths.
- No `#[allow]`/`#[expect]` suppressions; no first-party `unsafe`.
- Sorted-everything determinism; goldens only refresh with
  `HBR_UPDATE_GOLDENS=1`.
- New dependencies must be justified in the PR body and pass `cargo deny`
  (G4).

## PR checklist

The pull-request template (`.github/pull_request_template.md`) carries the
gate checklist and the mandatory Drift section — fill both.

## License

Dual-licensed MIT OR Apache-2.0; by contributing you agree your contributions
are licensed under both.
