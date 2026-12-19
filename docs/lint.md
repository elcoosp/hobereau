# hobereau lint (HM-115)

Lint and format run as cached graph actions, exactly like compiles: the
named linters — SwiftLint, swift-format, clang-format and clang-tidy —
ride the same process-spawn seam every other tool uses, and their
results cache per file in the A.6 `lint` domain over three digest
slots. Nothing is bundled: the binaries resolve on the host, their
BLAKE3 digests gate every spawn the way the plugin host gates plugin
executables, and a changed binary is a different key.

## Cache identity (A1)

One lint action per file, keyed by:

- the **tool digest** — the linter binary's own content digest (the
  toolchain-fingerprint slot of the key preimage);
- the **config digest** — the lint config file's content digest
  (`.swiftlint.yml`, `.swift-format`, `.clang-format`, `.clang-tidy`);
- the **file digest** — the linted source's content digest.

Editing any of the three moves the key; an unchanged file replays from
the cache without ever spawning the tool. The invocation-counter proof
runs in `crates/hbr-plugin/tests/hm115_pins.rs` (`a1_lint_results_
cached_per_file_by_tool_config_file_digest_invocation_counter`): the
cold build lints each file once, the warm build spawns zero tools, and
editing one file re-lints exactly that file.

## Argv surfaces

| Tool | Lint argv | Fmt argv |
|---|---|---|
| SwiftLint | `swiftlint lint --config <cfg> --reporter json <files>` | — |
| swift-format | `swift-format lint --configuration <cfg> <files>` | `swift-format format --configuration <cfg> <file>` |
| clang-format | `clang-format --style=file:<cfg> --dry-run --Werror <files>` | `clang-format --style=file:<cfg> <file>` |
| clang-tidy | `clang-tidy --config-file <cfg> <files>` | — |

Formatters print the corrected source to stdout; the linters' findings
ride stdout (SwiftLint's JSON reporter) or stderr (the clang-style
diagnostic lines).

## Reporter parsing (A2)

The reporter output parses fail-closed into `Diagnostic`s with spans:

- SwiftLint's `--reporter json`: a JSON array of violations with the
  documented fields (`character`, `file`, `line`, `reason`, `rule_id`,
  `severity`, `type`). Severities are exactly `Warning` and `Error`;
  any other word refuses typed (`HBR-2215`), never downgraded.
- The clang-style diagnostic line
  `path:line:column: severity: [category] message` that swift-format
  (and clang-tidy, and clang-format `--dry-run`) print to stderr. The
  bracketed category — leading or trailing — is the rule id.

Every finding is the registered wrapper diagnostic `HBR-2216` carrying
the tool's own message, a span at the reported position and the rule id
in context. Warning-severity findings feed the baseline ratchet;
error-severity findings fail the run regardless of any baseline.

Drift note: upstream swift-format (swiftlang/swift-format, checked
2026-12-19) exposes no JSON reporter — its stderr diagnostic lines are
the tool's report surface, and those recorded lines are what A2's
golden pins (the pin's wording names "Reporter JSON from …
swift-format"; the parser consumes swift-format's real report surface
and the drift is reported here rather than silently reconciled).

## fmt --write (A3)

`fmt_write` runs the formatter's real argv, applies the corrected
stdout bytes with the atomic write (temp + rename — never a torn file),
then re-lints the file and returns the re-lint's findings. A linter
that is not a formatter refuses before any spawn. The corrected bytes
and the re-lint verdict are what the pin requires: fixes land atomically
and the re-lint comes back clean.

## Changed files since a base

`changed_files_since` runs the real `git diff --name-only
--diff-filter=ACMR <base> --` surface through the driver seam and
returns the changed paths as hermetic repo-relative tokens — the
changed-files-since-base mode that scopes a lint run to what actually
moved.

## Baseline ratchet reuse

The findings feed the real `hbr_tui::ratchet` machinery (HM-105):
`check_lint_baseline` reads the checked-in `warnings-baseline-v1`
NDJSON document, computes the same warning keys the dedupe emits, and
fails only on NEW warnings — the carried ones stay silent.
`render_lint_baseline` renders the next baseline from a green run (the
ratchet's only allowed direction is down).

## Rust API

Everything lives in `hbr-plugin`: `LintTool`, `LintSpec`, `run_lint`,
`LintAction` (the graph node), `lint_report_value` (the canonical
`lint-report-v1` payload), `parse_swiftlint_report`, `parse_lines_report`,
`fmt_write`, `changed_files_since`, `check_lint_baseline`,
`render_lint_baseline`. The runnable demo:
`cargo run -p hbr-plugin --example lint_plan` (fakes the tools on
Linux; the real binaries ride the exact argv surfaces on macOS).
