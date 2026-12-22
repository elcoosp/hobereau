# CLI reference

Generated from the real command tree (`hbr_cli::cli::command_tree`),
in declaration order. Regenerate with `cargo xtask docs-site generate`.

## `hobereau`

The Rust-native build orchestrator for Apple platforms

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help
- `--version` — Print version

## `hobereau doctor`

Probe the toolchain and report per-check diagnostics

Arguments:

- `--settings-coverage <SETTINGS_COVERAGE>` — HM-45: add the flags catalog's per-target settings-coverage report (mapped vs not-supported settings) to the doctor JSON
- `--host <HOST>` — HM-102: add the ship-path report for a host class — `linux` censuses the repo's resources against the limits registry
- `--fix <FIX>` — HM-116: apply the safe fixes after the report — the cache directory repair and the stale daemon socket cleanup — and report every check as `fix_applied` or `no_safe_fix`. Hardware and toolchain checks are never touched
- `--bundle <BUNDLE>` — HM-124: write the support bundle instead of the probe report — the manifest-first redacted zip (versions, probes, config, last journals, tokenized plan, system info) the user reviews before sending anything. Dispatches before the pipeline stage: the bundle must work on a broken project. Nothing is ever sent automatically
- `--bundle-out <DIR>` — HM-124: the directory the bundle (the manifest and the zip) lands in. Defaults to `support-bundle` in the current directory
- `--exclude <PATH>` — HM-124 A3: exclude a manifest entry non-interactively (repeat: `--exclude plan.json --exclude probes.json`). The excluded names ride the manifest's `excluded` list
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help (see more with '--help')

## `hobereau issue`

Print the prefilled, non-sensitive issue URL (HM-124): the kind, the title, the version and the OS ride the query — never a path, a username or a secret. The support bundle attaches the detail; nothing is ever sent automatically

Arguments:

- `--kind <KIND>` — The issue kind (`bug`, `feature` — free text the template names)
- `--title <TITLE>` — The issue title (one line)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau unstable`

The unstable tier (HM-125 A3): list the registered experimental features and their gate state. The features themselves are reachable only behind the gates the list documents

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau unstable list`

List the registered experimental features, their descriptions and their enabled state (the `--unstable` flags ∪ the `[unstable]` table)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau unstable help`

Print this message or the help of the given subcommand(s)

## `hobereau plan`

Emit the deterministic plan dump (compile, link, bundle). The HM-122 A1 `--target` filter re-roots the plan at the target's transitive closure — only the closure loads, and the instrumented count rides the report's `load` field

Arguments:

- `--target <TARGET>` — Plan only the named target's transitive dependency closure
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau build`

Compile, link and assemble the project (HM-55 slice b: the v0.2 selection flags re-root the build, `--target` filters it and the tuple feeds the settings context; `--print-commands` and `--result-json` report the executed argv and the final object)

Arguments:

- `--workspace <PATH>` — The workspace selector (`-workspace PATH`)
- `--project <PATH>` — The project selector (`-project PATH`)
- `--package <PATH>` — The package selector (`-package PATH`)
- `--scheme <SCHEME>` — The scheme filter (`-scheme SCHEME`)
- `--target <TARGET>` — The target filter (`-target TARGET`)
- `--configuration <CONFIG>` — The configuration filter (`-configuration CONFIG`)
- `--destination <SPEC>` — The destination specifier (`-destination SPEC`)
- `--sdk <SDK>` — The SDK selector (`-sdk SDK`)
- `--arch <ARCH>` — The architecture selector (`-arch ARCH`)
- `--print-commands <PRINT_COMMANDS>` — Print every executed tool invocation's argv, one line each, on stderr after the run (the `RecordingDriver` log; cached actions print nothing)
- `--result-json <PATH>` — Write the final JSON result object to PATH (atomically)
- `--profile <PROFILE>` — The build profile (HM-60 A2): `default` or `dev-loop`. The `dev-loop` preset injects `Onone` + batch-mode incremental compilation + no dSYM + only the active arch into the settings stack's CLI layer — the inner-loop single-file fast path
- `--timing <TIMING>` — Render the per-phase timing breakdown (scan, compile, link, bundle, sign) from the journal after the build (HM-60 A3)
- `--watch <WATCH>` — Watch the repo and rebuild on change (HM-57 A4): the build runs as a cancellable subprocess; a relevant file change cancels the in-flight build and restarts it. Persists until a build fails
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau clean`

Remove `<repo>/build` and `<repo>/.hobereau`

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau cache`

Inspect and maintain the global content-addressed cache

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache stats`

The store's blob count and byte total

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache gc`

Sweep blobs no repo state or action-cache manifest references

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache verify`

Re-hash every referenced content blob; mismatches are quarantined

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache prefetch`

Download the action-entry blobs for a plan's keys in parallel and report coverage (HM-103 A4). HM-125: `--remote URL` fetches the missing keys through the real remote CAS tier (the REAPI HTTP client), reachable only behind the `remote-cache` unstable gate

Arguments:

- `--plan <PATH>` — The plan document (`hobereau plan --json` wrote it)
- `--remote <URL>` — The remote CAS base URL (`http://127.0.0.1:8080`). Refuses typed (`HBR-0934`) unless the `remote-cache` feature is enabled via `--unstable` or the `[unstable]` table
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache doctor`

The cache-miss doctor (HM-109 A2/A4): fold the recorded journals' key-preimage events into a bounded ring per action id, name the differing preimage field between consecutive keys of the same action id and report absolute-path leakage with the argv index

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cache help`

Print this message or the help of the given subcommand(s)

## `hobereau ci`

CI integrations (HM-103): emit provider configs (`ci init`)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau ci init`

Write the provider's config files into the worktree (an existing file whose bytes would change refuses typed; a re-run over the same bytes is a no-op)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help (see more with '--help')

### `hobereau ci help`

Print this message or the help of the given subcommand(s)

## `hobereau verify`

Rebuild in a scratch checkout at a different path and diff the output digests (R0); exits 1 when a target differs (A4)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau why`

Explain the reason chain for a target, file or action

Arguments:

- `--not <NOT>` — HM-109: invert the question — why did this NOT rebuild. The answer names each matched action's latest verdict (`cached` with the serving tier, or `ran` with its recorded reason); an unmatched query answers `matched: false` honestly
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau graph`

Render the compile-action DAG

Arguments:

- `--format <FORMAT>` — The render format
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help (see more with '--help')

## `hobereau diff`

Compare two artifacts: two Mach-O files or two bundle directories

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau diff-builds`

Compare two recorded builds' journals (HM-109 A3): the added, removed and changed actions with reasons and durations

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau explain`

Print the long-form documentation of a diagnostic code

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau resolve`

Resolve `SwiftPM` dependency versions into `Package.resolved` (HM-51): builds never resolve implicitly, this command owns the solve

Arguments:

- `--update <PKG>` — Re-solve these package identities even when a valid pin exists (`--update pkg`)
- `--offline <OFFLINE>` — Resolve from the recorded pins only; zero network I/O
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau init`

Detect the project inputs at PATH and write the minimal schema-valid `hobereau.toml` plus the `.gitignore` entries (HM-54 A1); an existing manifest is never overwritten without `--force`. Runs before the pipeline stage: the directory carries no manifest yet by definition

Arguments:

- `--force <FORCE>` — Overwrite an existing `hobereau.toml` (HM-54 A1)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau import-report`

Analyze the project inputs at PATH and report every unsupported feature with its HBR code, planned milestone and workaround, plus the readiness score (HM-54 A2/A3). Runs before the pipeline stage: a foreign project carries no manifest yet

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau list`

List the selected project's targets, configurations and schemes (HM-55 A2): stable and schema-versioned (`hobereau-list-v1`)

Arguments:

- `--workspace <PATH>` — The workspace selector (`-workspace PATH`)
- `--project <PATH>` — The project selector (`-project PATH`)
- `--package <PATH>` — The package selector (`-package PATH`)
- `--scheme <SCHEME>` — The scheme filter (`-scheme SCHEME`)
- `--target <TARGET>` — The target filter (`-target TARGET`)
- `--configuration <CONFIG>` — The configuration filter (`-configuration CONFIG`)
- `--destination <SPEC>` — The destination specifier (`-destination SPEC`)
- `--sdk <SDK>` — The SDK selector (`-sdk SDK`)
- `--arch <ARCH>` — The architecture selector (`-arch ARCH`)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau show-settings`

Show the resolved build settings of one (project, target, configuration, sdk) tuple (HM-55 A1) through the real settings engine; `--oracle PATH` checks the rendering against a recorded capture

Arguments:

- `--workspace <PATH>` — The workspace selector (`-workspace PATH`)
- `--project <PATH>` — The project selector (`-project PATH`)
- `--package <PATH>` — The package selector (`-package PATH`)
- `--scheme <SCHEME>` — The scheme filter (`-scheme SCHEME`)
- `--target <TARGET>` — The target filter (`-target TARGET`)
- `--configuration <CONFIG>` — The configuration filter (`-configuration CONFIG`)
- `--destination <SPEC>` — The destination specifier (`-destination SPEC`)
- `--sdk <SDK>` — The SDK selector (`-sdk SDK`)
- `--arch <ARCH>` — The architecture selector (`-arch ARCH`)
- `--oracle <PATH>` — The oracle capture fixture (settings-oracle-capture-v1) to check the rendered settings against
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau test`

Run the project's tests (HM-107 A3): `test --list` emits the `hobereau-test-list-v1` document the editors' Test Explorer reads (targets over the real lowering, cases from the recorded swift-testing streams); plain `test` spawns the real `swift test` runner through the sanctioned seam and reports results from the event stream (`hobereau-test-run-v1`)

Arguments:

- `--workspace <PATH>` — The workspace selector (`-workspace PATH`)
- `--project <PATH>` — The project selector (`-project PATH`)
- `--package <PATH>` — The package selector (`-package PATH`)
- `--scheme <SCHEME>` — The scheme filter (`-scheme SCHEME`)
- `--target <TARGET>` — The target filter (`-target TARGET`)
- `--configuration <CONFIG>` — The configuration filter (`-configuration CONFIG`)
- `--destination <SPEC>` — The destination specifier (`-destination SPEC`)
- `--sdk <SDK>` — The SDK selector (`-sdk SDK`)
- `--arch <ARCH>` — The architecture selector (`-arch ARCH`)
- `--list <LIST>` — List the collected tests instead of running them
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau daemon`

The resident daemon surface (HM-56, A.11 v0.3): `status` prints the `daemon-status-v1` document, `stop` asks the daemon to exit and `logs` serves the lifecycle ring

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau daemon status`

Print the running daemon's `daemon-status-v1` document (auto-spawns the daemon when none is running, so the surface always answers)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau daemon stop`

Ask the daemon to exit cleanly (no stale socket or lock)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau daemon logs`

Serve the daemon's lifecycle log ring

Arguments:

- `--tail <TAIL>` — How many lines to serve
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau daemon help`

Print this message or the help of the given subcommand(s)

## `hobereau cas`

The compilation-cache proxy surface (HM-62, A.11 v0.3): `cas proxy` prints the proxy's backing-store status over the real `hbr-cas` store; `cas gc` runs the proxy's mark-sweep GC over that store (HM-62 A4: "GC ... apply"); `xcode-env` prints the `COMPILATION_CACHE_*` build settings that route xcodebuild at the proxy socket (the FENCE holds: no Xcode project modification, ADR-0024)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cas proxy`

Print the proxy's backing-store status (the real `hbr-cas` action cache and content store the proxy fronts, ADR-0024 §2)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cas gc`

Run the proxy's mark-sweep GC over the real `hbr-cas` content store and print the `casproxy-gc-v1` sweep report (HM-62 A4: "GC ... apply"). Marks every content blob referenced by an action-cache manifest, sweeps the rest through the real `CasStore:: mark_sweep_content` (HM-10)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cas serve`

Serve the LLVM `RemoteCacheProto` daemon (ADR-0024 §"Decision" 3: "The proxy is a local Unix-socket gRPC server, the shape Tuist and Bitrise both use"): binds the real tonic server over the socket, prints the `casproxy-serve-v1` startup document as the one JSON line and serves until terminated. xcodebuild points at the socket through `xcode-env`'s `COMPILATION_CACHE_REMOTE_SERVICE_PATH` (the FENCE holds — no Xcode project modification)

Arguments:

- `--socket <PATH>` — The Unix socket path the daemon binds (an existing path fails the bind — the daemon never unlinks another process's socket)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau cas help`

Print this message or the help of the given subcommand(s)

## `hobereau profile`

Turn a recorded journal into answers (HM-64, A.11 v0.3): the `profile-report-v1` document — the critical path (A1), the cache savings (A2) and the what-if replay (A4) — plus the self-contained `--html` report and the `profile-diff-v1` comparison (`--diff BEFORE`)

Arguments:

- `--jobs <JOBS>` — The what-if job count (the default is 1 — the serial replay the pin names)
- `--html <PATH>` — Write the self-contained HTML report to PATH
- `--diff <JOURNAL>` — Diff against the BEFORE journal (A = BEFORE, B = JOURNAL)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau xcode-env`

Print the `COMPILATION_CACHE_*` build settings that route xcodebuild at the compilation-cache proxy socket (HM-62, ADR-0024 §"Decision" 4: the FENCE holds — no Xcode project modification, only build settings; the user wires them)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau sdk`

Import a user-supplied Apple SDK or Xcode archive into the content-fingerprinted cache (HM-101, ADR-0031). The FENCE holds in the surface too: `sdk` carries an import verb and no export verb

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau sdk import`

Import an `Xcode.xip`, `Xcode.app` or SDK archive into the content-fingerprinted cache directory the archive's own digest names (HM-101 A1). Prints the `sdk-import-v1` report; a re-import of the same archive is a recorded no-op

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau sdk help`

Print this message or the help of the given subcommand(s)

## `hobereau tui`

The terminal dashboard (HM-104, A.11 v0.8): replays a recorded journal with proportional timing (A4), attaches to the running daemon, or renders the plain/json/ninja fallbacks (A2); the cancel key ends the session with the documented interrupted code (A3)

Arguments:

- `--replay <JOURNAL>` — The recorded journal to replay (schema-1 NDJSON)
- `--attach <ATTACH>` — Attach to the running daemon's status over its socket
- `--speed <SPEED>` — The replay speed multiplier (10 = 10x)
- `--progress <PROGRESS>` — The progress output mode (A2: a non-TTY auto falls back to plain lines without escape sequences)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help (see more with '--help')

## `hobereau bsp`

The Build Server Protocol server (HM-106): serves the JSON-RPC surface SourceKit-LSP speaks over stdio until `shutdown`/`exit`. A BSP client spawns it through the discovery files the root carries

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau compdb`

Export the clangd compilation database (HM-106 A4): every C-family TU of the real target table, each argv the real factory output with tokens resolved, validated and written atomically

Arguments:

- `--out <PATH>` — The output path (default `build/compile_commands.json` under the root)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau generate`

Generate the deterministic `.xcodeproj` for the selected project (HM-110): synchronized folders over the real target table, the `hobereau` external build target and one shared scheme per native target. Xcode becomes the viewer/debugger; builds stay hobereau's. Regeneration is byte-identical, so `--check` refuses a drift (`HBR-2502`) instead of writing

Arguments:

- `--check <CHECK>` — Verify the on-disk project matches a fresh generation instead of writing; a byte mismatch refuses typed (exit 1)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau xcodebuild`

The `xcodebuild` compatibility shim (HM-111): the raw xcodebuild argv rides verbatim — the single-dash surface never reaches clap's parser. The recorded markers and exit codes, the query surfaces over the real lowering, and the opt-in `--install-shim PATH` (the fence: no silent installation) live in the `hbr_cli::xcodebuild` runner

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau plugin`

The out-of-process plugin surface (HM-112, A.11 v0.8): `plugin add <url>@<digest>` pins an audited local binary into `hobereau.toml` (never a download — remote schemes refuse typed) and `plugin list` prints the declared plugins as the `plugin-list-v1` document

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau plugin add`

Pin an audited local plugin binary into `hobereau.toml` as `[plugins.<name>]`: the actual BLAKE3 digest of the binary must equal the pinned one (fail closed, `HBR-2202`) and a already-declared name refuses (`HBR-2201`)

Arguments:

- `--name <NAME>` — The plugin's name (default: the binary's file stem)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau plugin list`

Print the `plugin-list-v1` document over the parsed `[plugins.*]` tables

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau plugin help`

Print this message or the help of the given subcommand(s)

## `hobereau doc`

The documentation front end (HM-114): `doc build` plans and runs the symbol-graph extraction and `docc convert` actions through the process seam (the typed `HBR-0633` probe refusal on a host without docc) and applies the deterministic static-hosting transform under `--base-path`; `doc preview` hands the real `docc preview` argv to the driver in the foreground (docc's own local server — the FENCE: no hosting service)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau doc build`

Plan and run the documentation actions for one target to `build/docs/<target>`, optionally rewriting the output tree for static hosting under `--base-path`

Arguments:

- `--target <TARGET>` — The target to document (the doc actions are per-target)
- `--base-path <BASE_PATH>` — The static hosting base path (a rooted URL prefix, e.g. `/docs`); the transform is validated (`HBR-0636`) before any tree is touched
- `--symbol-graph-only <SYMBOL_GRAPH_ONLY>` — Synthesize a minimal catalog when the target has none (symbol-graph-only docs, HM-114 A3)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau doc preview`

Run the extraction half, then docc's own preview server over the built catalog in the foreground

Arguments:

- `--target <TARGET>` — The target to document
- `--symbol-graph-only <SYMBOL_GRAPH_ONLY>` — Synthesize a minimal catalog when the target has none
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau doc help`

Print this message or the help of the given subcommand(s)

## `hobereau complete`

The HM-116 completion surfaces: `complete <shell>` prints the static script for one of the five shells (generated over this exact command tree) and `complete-words -- <words>` answers the dynamic value completion — targets, schemes and destinations from the real project lowering. Both dispatch before the pipeline stage; completion never errors

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau complete-words`

The dynamic completion entry point the shells call back into: the words so far (the last one is the partial being completed), the candidates one per line on stdout

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau config`

The layered-configuration surface (HM-116): `config get`, `config set` (validate, then write the user layer atomically), `config edit` (spawn `$EDITOR` over the user config) and `config list`. Dispatches before the pipeline stage

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau config get`

Print the effective value of one writable key and the layer that won (`config get build.jobs`)

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau config set`

Validate the value against the key's schema by resolving the stack with it, then write the user layer through the atomic seam

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau config edit`

Spawn `$EDITOR` (or `VISUAL`) over the user config file through the sanctioned process seam; a missing editor refuses typed

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau config list`

Print every writable key with its effective value and origin

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

### `hobereau config help`

Print this message or the help of the given subcommand(s)

## `hobereau env`

Print the `hobereau-env-v1` environment report (HM-116): versions, resolved paths, daemon socket, effective config values and the network policy. Zero subprocesses, zero network

Arguments:

- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau upgrade`

The explicit upgrade surface (HM-116): check the latest release (the one networked command) and, under `--apply`, download the host archive through the sanctioned seam and replace the running binary atomically. Nothing downloads without `--apply`

Arguments:

- `--apply <APPLY>` — Download the release archive for this host and replace the running binary atomically (the check alone never downloads)
- `--repo <PATH>` — The worktree root (A.11 global flags)
- `--json <JSON>` — One final JSON object per command on stdout (A.11)
- `--dry-run <DRY_RUN>` — Emit the plan instead of building (`build --dry-run`)
- `--verbose <VERBOSE>` — Print every tool invocation's deterministic record (the `RecordingDriver` log) to stderr after the command runs
- `--ci <CI>` — CI mode (HM-103): no interactive output, workflow-command annotations, a Markdown step summary when `GITHUB_STEP_SUMMARY` is set; deterministic bytes, never ANSI-painted
- `--jobs <N>` — Bounded scheduler concurrency; 0 means `num_cpus` (A.11)
- `--linker <BACKEND>` — The §5.5 backend policy: auto | peregrine | ld64 (A.11)
- `--verify-cas <VERIFY_CAS>` — Re-execute cache-hit actions and compare digests (§5.2)
- `--chaos <SEED>` — Run the build under the HM-119 chaos fault schedule (optional seed; development aid — the faults land through the real driver, cache and store seams and the cache integrity is swept after the run)
- `--unstable <FEATURE>` — HM-125: enable an experimental feature for this run (repeatable; `hobereau unstable list` names the registry). The `[unstable] features` table enables the same features repo-wide
- `--help` — Print help

## `hobereau help`

Print this message or the help of the given subcommand(s)

### `hobereau help doctor`

Probe the toolchain and report per-check diagnostics

### `hobereau help issue`

Print the prefilled, non-sensitive issue URL (HM-124): the kind, the title, the version and the OS ride the query — never a path, a username or a secret. The support bundle attaches the detail; nothing is ever sent automatically

### `hobereau help unstable`

The unstable tier (HM-125 A3): list the registered experimental features and their gate state. The features themselves are reachable only behind the gates the list documents

### `hobereau help plan`

Emit the deterministic plan dump (compile, link, bundle). The HM-122 A1 `--target` filter re-roots the plan at the target's transitive closure — only the closure loads, and the instrumented count rides the report's `load` field

### `hobereau help build`

Compile, link and assemble the project (HM-55 slice b: the v0.2 selection flags re-root the build, `--target` filters it and the tuple feeds the settings context; `--print-commands` and `--result-json` report the executed argv and the final object)

### `hobereau help clean`

Remove `<repo>/build` and `<repo>/.hobereau`

### `hobereau help cache`

Inspect and maintain the global content-addressed cache

### `hobereau help ci`

CI integrations (HM-103): emit provider configs (`ci init`)

### `hobereau help verify`

Rebuild in a scratch checkout at a different path and diff the output digests (R0); exits 1 when a target differs (A4)

### `hobereau help why`

Explain the reason chain for a target, file or action

### `hobereau help graph`

Render the compile-action DAG

### `hobereau help diff`

Compare two artifacts: two Mach-O files or two bundle directories

### `hobereau help diff-builds`

Compare two recorded builds' journals (HM-109 A3): the added, removed and changed actions with reasons and durations

### `hobereau help explain`

Print the long-form documentation of a diagnostic code

### `hobereau help resolve`

Resolve `SwiftPM` dependency versions into `Package.resolved` (HM-51): builds never resolve implicitly, this command owns the solve

### `hobereau help init`

Detect the project inputs at PATH and write the minimal schema-valid `hobereau.toml` plus the `.gitignore` entries (HM-54 A1); an existing manifest is never overwritten without `--force`. Runs before the pipeline stage: the directory carries no manifest yet by definition

### `hobereau help import-report`

Analyze the project inputs at PATH and report every unsupported feature with its HBR code, planned milestone and workaround, plus the readiness score (HM-54 A2/A3). Runs before the pipeline stage: a foreign project carries no manifest yet

### `hobereau help list`

List the selected project's targets, configurations and schemes (HM-55 A2): stable and schema-versioned (`hobereau-list-v1`)

### `hobereau help show-settings`

Show the resolved build settings of one (project, target, configuration, sdk) tuple (HM-55 A1) through the real settings engine; `--oracle PATH` checks the rendering against a recorded capture

### `hobereau help test`

Run the project's tests (HM-107 A3): `test --list` emits the `hobereau-test-list-v1` document the editors' Test Explorer reads (targets over the real lowering, cases from the recorded swift-testing streams); plain `test` spawns the real `swift test` runner through the sanctioned seam and reports results from the event stream (`hobereau-test-run-v1`)

### `hobereau help daemon`

The resident daemon surface (HM-56, A.11 v0.3): `status` prints the `daemon-status-v1` document, `stop` asks the daemon to exit and `logs` serves the lifecycle ring

### `hobereau help cas`

The compilation-cache proxy surface (HM-62, A.11 v0.3): `cas proxy` prints the proxy's backing-store status over the real `hbr-cas` store; `cas gc` runs the proxy's mark-sweep GC over that store (HM-62 A4: "GC ... apply"); `xcode-env` prints the `COMPILATION_CACHE_*` build settings that route xcodebuild at the proxy socket (the FENCE holds: no Xcode project modification, ADR-0024)

### `hobereau help profile`

Turn a recorded journal into answers (HM-64, A.11 v0.3): the `profile-report-v1` document — the critical path (A1), the cache savings (A2) and the what-if replay (A4) — plus the self-contained `--html` report and the `profile-diff-v1` comparison (`--diff BEFORE`)

### `hobereau help xcode-env`

Print the `COMPILATION_CACHE_*` build settings that route xcodebuild at the compilation-cache proxy socket (HM-62, ADR-0024 §"Decision" 4: the FENCE holds — no Xcode project modification, only build settings; the user wires them)

### `hobereau help sdk`

Import a user-supplied Apple SDK or Xcode archive into the content-fingerprinted cache (HM-101, ADR-0031). The FENCE holds in the surface too: `sdk` carries an import verb and no export verb

### `hobereau help tui`

The terminal dashboard (HM-104, A.11 v0.8): replays a recorded journal with proportional timing (A4), attaches to the running daemon, or renders the plain/json/ninja fallbacks (A2); the cancel key ends the session with the documented interrupted code (A3)

### `hobereau help bsp`

The Build Server Protocol server (HM-106): serves the JSON-RPC surface SourceKit-LSP speaks over stdio until `shutdown`/`exit`. A BSP client spawns it through the discovery files the root carries

### `hobereau help compdb`

Export the clangd compilation database (HM-106 A4): every C-family TU of the real target table, each argv the real factory output with tokens resolved, validated and written atomically

### `hobereau help generate`

Generate the deterministic `.xcodeproj` for the selected project (HM-110): synchronized folders over the real target table, the `hobereau` external build target and one shared scheme per native target. Xcode becomes the viewer/debugger; builds stay hobereau's. Regeneration is byte-identical, so `--check` refuses a drift (`HBR-2502`) instead of writing

### `hobereau help xcodebuild`

The `xcodebuild` compatibility shim (HM-111): the raw xcodebuild argv rides verbatim — the single-dash surface never reaches clap's parser. The recorded markers and exit codes, the query surfaces over the real lowering, and the opt-in `--install-shim PATH` (the fence: no silent installation) live in the `hbr_cli::xcodebuild` runner

### `hobereau help plugin`

The out-of-process plugin surface (HM-112, A.11 v0.8): `plugin add <url>@<digest>` pins an audited local binary into `hobereau.toml` (never a download — remote schemes refuse typed) and `plugin list` prints the declared plugins as the `plugin-list-v1` document

### `hobereau help doc`

The documentation front end (HM-114): `doc build` plans and runs the symbol-graph extraction and `docc convert` actions through the process seam (the typed `HBR-0633` probe refusal on a host without docc) and applies the deterministic static-hosting transform under `--base-path`; `doc preview` hands the real `docc preview` argv to the driver in the foreground (docc's own local server — the FENCE: no hosting service)

### `hobereau help complete`

The HM-116 completion surfaces: `complete <shell>` prints the static script for one of the five shells (generated over this exact command tree) and `complete-words -- <words>` answers the dynamic value completion — targets, schemes and destinations from the real project lowering. Both dispatch before the pipeline stage; completion never errors

### `hobereau help complete-words`

The dynamic completion entry point the shells call back into: the words so far (the last one is the partial being completed), the candidates one per line on stdout

### `hobereau help config`

The layered-configuration surface (HM-116): `config get`, `config set` (validate, then write the user layer atomically), `config edit` (spawn `$EDITOR` over the user config) and `config list`. Dispatches before the pipeline stage

### `hobereau help env`

Print the `hobereau-env-v1` environment report (HM-116): versions, resolved paths, daemon socket, effective config values and the network policy. Zero subprocesses, zero network

### `hobereau help upgrade`

The explicit upgrade surface (HM-116): check the latest release (the one networked command) and, under `--apply`, download the host archive through the sanctioned seam and replace the running binary atomically. Nothing downloads without `--apply`

### `hobereau help help`

Print this message or the help of the given subcommand(s)

