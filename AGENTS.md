# AGENTS.md — hobereau agent session protocol

This repository is built milestone by milestone by AI agents. The plan of
record is [`ROADMAP.md`](ROADMAP.md) (Architecture v2 = its Part A, mirrored
in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)); one machine-readable file
per milestone lives in [`milestones/`](milestones/).

## Session protocol (ROADMAP Part C.1, condensed)

1. Read `ROADMAP.md` and the target milestone file fully, including front
   matter. The superseded v1 architecture is archived verbatim at
   `docs/archive/ARCHITECTURE-v1.md` — read it only to understand legacy code
   that a v2 milestone must refactor.
2. Select the lowest-ID milestone with `status: todo` (or `partial`) whose
   `depends_on` are all `done` **in code** (verify in the repository, never
   trust the status field). Skip `needs-hardware`/`needs-spike` items whose
   prerequisite is unmet. Never invent milestones, crates, features or
   commands (C.2).
3. Spike first when the milestone names a research spike (C.6).
4. TDD order: for each acceptance pin, write the failing test quoting the pin
   verbatim in a comment, then implement. Small atomic Conventional Commits
   (C.3: scopes are crate names without `hbr-`).
5. Implement trait/impl, wiring, public API, rustdoc, a runnable example,
   benches where a budget exists, and registry entries for new diagnostics.
6. Run `cargo xtask gates` (G0-G7, exactly what CI runs). Never merge red.
7. Update the milestone file's Progress log; check off nothing silently.
8. PR body: summary, acceptance-pin checklist with test names, gate output,
   bench numbers, a **Drift** section (plan vs code differences), upstream-gap
   notes, follow-ups.

## Hard conventions (C.3)

- Diagnostic codes: append to `crates/hbr-diag/registry.toml` inside your
  crate's block; never renumber or reuse; every error enum implements
  `diagnostic()`; remediation starts with a lowercase verb and never contains
  absolute paths.
- No `#[allow]`, `#[expect]`, `cfg_attr(allow)` outside `[lints.clippy]` with
  a rationale comment. No first-party `unsafe` (`unsafe_code = forbid`).
- Goldens update only with `HBR_UPDATE_GOLDENS=1`.
- Never use wall-clock, absolute paths, hostnames or usernames in anything
  keyed or cached.
- T3/T4/T5 tests are `#[ignore]` + feature gates, never required for a session
  gate.
- Stop and report (C.9) when a pin is untestable as written, pins conflict, a
  dependency is missing in code, a spike returns no-go, or an upstream
  contradicts the plan. Prefer a precise question in the PR body over
  speculative code.

## Doc governance (C.8)

The plan changes only through a docs milestone or an ADR merged by a human.
When code and plan disagree, report it in the PR **Drift** section; do not
silently reconcile. Append-only contracts: diagnostic registry, event schema,
manifest schema, CLI surface.
