# CI integrations and `--ci` mode (HM-103)

hobereau's CI surface: provider config emission, a non-interactive run
mode whose diagnostics arrive as the CI system's native annotations, a
Markdown step summary, and a cache warm-up that reports its coverage.
Everything `--ci` produces is deterministic bytes — no wall clock, no
host data — so the same run renders the same log on every machine.

## `ci init <provider>`

Writes the provider's config files into the worktree:

| Provider | Files |
|---|---|
| `github` | `.github/workflows/hobereau.yml` |
| `gitlab` | `.gitlab-ci.yml` |
| `buildkite` | `.buildkite/pipeline.yml` |
| `circleci` | `.circleci/config.yml` |
| `bitrise` | `bitrise.yml` |

The templates are static bytes (`ci init` twice is a no-op; a differing
existing file refuses typed instead of being overwritten). The GitHub
workflow carries the whole pipeline: checkout, the install step, `plan`,
the action-cache warm-up (`cache prefetch --plan hobereau-plan.json`)
and `--ci build`; the `id-token: write` permission is the OIDC wiring
the remote cache auth rides (the HM-98 policy's `ci_ref`).

```sh
hobereau ci init github
```

## `--ci` mode

`hobereau --ci <command>` is the non-interactive surface:

- no ANSI painting anywhere, and the interactive progress drain is
  suppressed (`--verbose`'s NDJSON log still runs — it is the artifact
  CI uploads, not interactive output);
- failing diagnostics render as **workflow-command annotations** on
  stderr — `::error file=…,title=HBR-0912::message` — with the
  documented escaping (`%`→`%25`, CR→`%0D`, LF→`%0A`; properties also
  escape `:` and `,`). Errors and warnings annotate; notes and help do
  not;
- when `GITHUB_STEP_SUMMARY` names a file, every run also writes the
  **Markdown step summary** (the status line, the diagnostics and the
  schema footer) to it.

`--ci` and `build --watch` are opposed modes and refuse at usage level
(exit 2).

## `cache prefetch`

```sh
hobereau plan --json > hobereau-plan.json
hobereau cache prefetch --plan hobereau-plan.json
```

Downloads the action-cache entries for the plan's action keys — in
parallel (`--jobs` bounds the workers) — verifies each entry parses and
validates as the `OutputManifest` schema, and lands it in the local
action cache, so the next `build` hits the warmed keys. The report
(`cache-prefetch-report-v1`) counts `wanted`, `local_hits`,
`downloaded`, `missed` and `quarantined`; a poisoned entry is never
stored. With no remote backend configured every non-local key is an
honest miss and the report still prints (`backend: "none"`).

## Diagnostics

- `HBR-0916` — a plan document the prefetch cannot use (unreadable, not
  a hobereau plan, or an action node without its key).

## Test tiers

The pin suite is `crates/hbr-cli/tests/hm103_pins.rs` (A1–A4 quoted
verbatim; the provider templates, the summary and the annotations are
golden-pinned; the prefetch rides the real `hbr_remote::BlobBackend`
trait over an in-memory backend). A1's `actionlint` leg runs the real
linter when it is on the PATH — the CI lane installs it — and stands on
the structural legs otherwise.
