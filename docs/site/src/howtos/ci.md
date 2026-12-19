# CI pipelines

`hobereau ci init github` writes a GitHub Actions workflow for the
project: checkout, the install step, `plan`, the action-cache warm-up
and the `--ci build` run.

```sh
hobereau ci init github
```

The templates are static bytes; `ci init` twice is a no-op, and a
differing existing file refuses typed instead of being overwritten.

## `--ci` mode

`hobereau --ci <command>` is the non-interactive surface: no ANSI
painting, failing diagnostics rendered as workflow-command annotations
(`::error file=…,title=HBR-0912::message` with the documented escaping),
and a Markdown step summary written to `GITHUB_STEP_SUMMARY` when the
variable names a file.

## Warm the cache from the plan

```text
hobereau plan --json > hobereau-plan.json
hobereau cache prefetch --plan hobereau-plan.json
```

downloads the plan's action keys in parallel, verifies each entry as an
`OutputManifest`, and lands it in the local tier — so the first
`--ci build` of a warm runner is a no-op build. Both commands probe the
host toolchain first, so they run where the toolchain lives (a macOS
workstation or a macOS CI job); on a toolchain-less host `hobereau plan`
refuses typed with the probe diagnostic instead of degrading. See
[remote cache](remote-cache.md) for the backend configuration.

## Exit codes

The CLI maps every outcome to three exit codes — `0` success, `1`
failure with a registered `HBR-` diagnostic, `2` invalid usage — and
the annotation carrying the failure names its code, so a CI log
answers "what broke" without re-running.
