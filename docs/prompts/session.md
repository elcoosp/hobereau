Task: github.com/elcoosp/hobereau. Gates green pre-handoff. Deliver ship.toml.
Goal: ship real, plan-aligned architectural work — not invented features and not busywork. Milestones must be proven-undone by evidence, not assumed.

1 Read `status.md` FIRST (if it exists in the repo root) to understand the previous session's handoff state and exactly where work stopped. Then read the new `ROADMAP.md` and the `milestones/` directory.
**CRITICAL CONTEXT:** `docs/archive/Architecture.md` (and the legacy code built on it) is completely superseded by the new ROADMAP. Treat the old architecture as deprecated legacy that must be refactored/replaced to match the new plan. Do not use it as the source of truth for plan reconciliation; only read it to understand legacy code that needs tearing down.
Reconcile NEW ROADMAP ↔ code ↔ history: build a table `ROADMAP item → claimed status → codebase evidence (paths/symbols/greps) → git-log/branch evidence → verdict (done|partial|missing|stale-plan|needs-refactor)`.
Check both drift directions: plan-says-done-but-missing, and code-has-it-but-plan-says-todo. Note each plan doc's last-touched commit and whether newer code commits have superseded it. Scan `git log --oneline -50`, `git log --oneline --all -- <candidate paths>`, and `git branch -a` for in-flight/partial/reverted work. Elsewhere: note docs drift; classify works/stubs/missing/seams; flag mutually-exclusive features & nightly-only benches; identify 1-2 micro-debt items (`todo!()`, dead code, weak errors) and missing consumer examples.

2 Pick M1 and M2 STRICTLY from the NEW ROADMAP reconciliation table — never invent, improvise, or "design" milestones.
Eligibility for M1, in order: (a) verdict `missing` (preferred), `partial`, or `needs-refactor` (if the current code implements the old archived architecture and must be rewritten to match the new ROADMAP); (b) meets the M1 quality bar below (net-new capability or architectural seam — skip plan items that are merely bugfixes/chores; if no seam item is eligible, STOP and report); (c) all plan-listed dependencies exist in code; (d) earliest per plan ordering (lowest ID / first listed).
**REFACTOR DIRECTIVE:** If the milestone requires a massive refactor or teardown of the old architecture to align with the new ROADMAP, DO NOT shy away from it. Delete, rewrite, and rewire as necessary to achieve the new architectural vision. Do not pick `done` or `stale-plan` items — report that drift instead.
Prove not-already-done with grep/path evidence (e.g. `grep -rn "TraitName\|fn new_api\|mod name"` returns empty or only partial/stub/legacy-code). If the plan contradicts itself, references removed modules, or names no next milestones, STOP and report — do not substitute invented milestones. Do not edit plan docs to match reality; report drift in the PR body (exception: a plan doc is itself the milestone's deliverable).
M1 REQUIRED, fully implemented: trait + impl + wire-up + public API + tests + rustdocs + example, no stubs/todo!/dead scaffolding; new seams follow the codebase's existing observability and error-context conventions. Doc-drift fixes, micro-debt cleanup, `examples/` demo are ADDITIVE — not substitutes for the milestone.
Implement M2 fully only if M1 is green end-to-end; never ship a partial milestone. Cite plan doc path+section AND codebase+git-log evidence for each milestone in `.github/pr-body.md`.
PREFIX ∈ feat|fix|docs|refactor|perf|chore|build|test|ci|style|revert (feat only net-new, refactor for big structural changes).
SLUG kebab ≤40 chars. BRANCH = "PREFIX/SLUG".
PR_TITLE = "prefix: slug description" (≤72 chars, Conventional Commits regex).

3 TDD failing tests → impl → bench; one full red→green cycle per milestone; M1 green (tests + bench + example) before M2. The first failing test must encode the plan's acceptance criterion for the milestone — quote the plan line it pins (in the test or the PR body) so reviewers can verify plan-fidelity.

4 No commits; leave tree dirty. Author:
• `.github/pr-body.md` — reviewer-facing description of the CODEBASE work, not ship ceremony. Sections: (a) Plan reconciliation: source doc/path+section per milestone, verdict, codebase+git-log evidence, and why this item over earlier/later plan items; (b) M1 (and M2 if done): capability, why now, design decisions/tradeoffs (especially regarding the refactor from the old architecture); (c) modules/traits/APIs touched + new seams (paths); (d) test + bench evidence (commands and results); (e) docs drift fixed + micro-debt cleaned (files); (f) new `examples/` and how to run; (g) remaining gaps/risks (incl. plan-vs-code drift left unresolved). Closing line: "Per-file history lives on `<BRANCH>`." No branch/gate/ship.toml process narration.
• `status.md` at repo root — THE HANDOFF DOCUMENT. This is the most critical file for future sessions. It must comprehensively summarize: what was just completed, the exact current state of the refactor, architectural decisions made, what is explicitly left undone, and step-by-step instructions for the next agent on where to start next (which files to read first, which tests to run, what the next immediate micro-step is).
• `ship.toml` at repo root (see §6). One [[commit]] block per dirty file: every file gets its own conventional commit.
Ensure `ship.toml` and `.github/pr-body.md` are gitignored. `status.md` must be tracked/preserved for the next session (add to tree, do not ignore).
Record `git rev-parse HEAD` as `base_commit` in `ship.toml`.
Install & Validate: Run `cargo install --git https://github.com/elcoosp/ship` then run `ship validate` (MUST be run while the tree is dirty). Fix all reported errors and re-run until it exits 0. Do not proceed until validation passes.
Zip `hobereau-<SLUG>.zip` into the downloads folder = FULL tree: git ls-files + explicit untracked enumeration (ship.toml, .github/pr-body.md, status.md, new src/tests/benches/examples). Do NOT rely on `--others --exclude-standard`.
Exclude ONLY .git/, target/, node_modules/, caches; never src/tests/docs/config/lock/CI; not changed-only.
Prove: Cargo.toml / Cargo.lock / .gitignore / CI / src present; no target/.git/escape.

5 Gates: fmt --all --check; clippy --workspace --all-targets --all-features -- -D warnings -W pedantic (zero warnings); zero #[allow]/#![allow]/#[expect]/cfg_attr(allow) outside `[lints.clippy]` + rationale; grep -rnE '#!?[(allow|expect)(|cfg_attr([^)]*_allow(' src/ crates/ tests/ benches/ examples/ build.rs 2>/dev/null empty; test --all-features; test --benches. Conflict features → --features ci-bundle.

6 ship.toml (the deliverable):
[delivery]
branch = "refactor/my-slug" # Use refactor/ if the milestone was primarily a teardown/rebuild
pr_title = "refactor: my slug"
pr_body = ".github/pr-body.md"
base_commit = "<git rev-parse HEAD hash>"
[[commit]]
message = "refactor(scope): description"
files = ["path/to/file"]

# ... one block per dirty file ...

AI Constraints (enforced by `ship validate`):
• branch starts with a valid prefix.
• pr_body = .github/pr-body.md (gitignored); content describes codebase milestone work (M1/M2), not ship process.
• base_commit = valid 40-char Git SHA.
• messages Conventional Commits (subject ≤ 72).
• exactly one [[commit]] block per dirty file, each with exactly one path in `files`; one commit per file, no multi-file commits.
• message describes that file's specific change; order blocks so dependencies land first (trait → impl → test → example).
• every dirty file lists exactly once (union check).

7 Report briefly: reconciliation verdicts (per candidate plan item: done/partial/missing/stale-plan/needs-refactor + evidence), M1 (done) / M2 (done|deferred) + source doc/path+section + prefix/slug, files/tests/bench, gates, zip proof, ship.toml validity, not-run, contrib (≈N commits + 1 PR), and a brief summary of what was written in `status.md` for the next handoff.
