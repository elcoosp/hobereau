# The documentation site (HM-117)

The site under `docs/site/` is an mdBook tree whose reference pages are
**generated from code**, so they cannot drift from the behavior they
document. The engine lives in the `xtask` crate
(`xtask/src/docs_site.rs`); the commands are:

```sh
cargo xtask docs-site generate   # write the generated page set
cargo xtask docs-site check      # fail when a committed page is stale
cargo xtask docs-site links      # resolve every internal + pinned external link
cargo xtask docs-site snippets   # run every tagged shell snippet
```

## What is generated from code

| page | source of truth |
|---|---|
| `src/reference/cli.md` | the real command tree (`hbr_cli::cli::command_tree()`) — every subcommand, argument and flag |
| `src/reference/config.md` | the real config schema (`hbr_model::config_json_schema()`) — every key, type, default and description |
| `src/reference/diagnostics.md` | the real registry (`hbr_diag::registry::Registry::load` over `crates/hbr-diag/registry.toml`) — every code, message and remediation |
| `src/reference/events.md` | the real journal schema (`hbr_events::Event::known_kinds()`, `JOURNAL_SCHEMA`) — envelope and every event kind |
| `src/versions.md` | the milestone front matter — a release minor lists exactly when every milestone row of its train is `done` |

`cargo xtask docs-site check` regenerates the set in memory and
byte-compares it with the committed files: a stale page fails CI (this
is the A1 pin; the CI `docs-site` job runs check, links and snippets on
every push and PR). The G10 gate (generated-docs and link check,
ROADMAP section A.12) joins the session gate list at the next
gates-list bump — the `gates` parity test pins G0-G7 exactly, so until
then this job is the CI half of the same contract.

## Tagged shell snippets (A2)

Every ```` ```sh ```` fence in the site tree executes in CI: the runner
copies the pinned fixture project (`examples/hello-macos`), puts the
real `hobereau` binary on `PATH` and runs the script through the
`hbr-exec` seam with `sh -c`. The trycmd-style convention:

- a script exits non-zero by default only if the command fails; a line
  `# expect-exit: N` sets the expected exit (the
  [migrate how-to](site/src/howtos/migrate-from-xcodebuild.md) uses it
  to document the typed no-overwrite refusal);
- a fence tagged ```` ```sh macos ```` runs on the macOS docs job; on a
  Linux runner the job fails honestly while such snippets are
  unexecuted, so a macos tag is a promise to wire the macOS half.

Snippets that need the Apple toolchain (planning, prefetching) are
shown as `text` fences with a note — they are documented, not
executed, because the docs job runs on a toolchain-less Linux runner.

## Link check (A3)

Internal links must resolve to an existing page and, when they carry a
fragment, to an existing heading (GitHub-style slugs). External links
must be pinned in `docs/site/external-links.toml` — one exact URL per
line; a `#fragment` on a pinned URL is allowed. An unpinned external
link fails the check, so adding an external reference is a reviewed
change, not a drive-by.

## Version selector (A4)

`docs/site/src/versions.md` lists every released minor — computed from
the milestone front matter through the shared
`docs_check::parse_front_matter` parser (no mirror parser). A train
with an open row (for example a hardware-gated T3 half still pending)
is not listed; when its rows flip, the selector regenerates and the
staleness check enforces the flip.

## Curated content

The concepts (hermeticity, action keys, cache tiers, R0), the how-tos
(migrate from xcodebuild, CI, remote cache, Linux ship, signing), the
compatibility summary, the ADR index and the FAQ are curated pages in
`docs/site/src/`. `book.toml` sets `create-missing = false`, so an
SUMMARY entry without its page fails an mdBook build too.
