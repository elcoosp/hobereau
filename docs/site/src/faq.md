# FAQ

## Is hobereau telemetry-free?

Yes — the fence is explicit: there is no telemetry, and the binary
performs no network I/O by default. The journal is a local file the
user owns; `hobereau upgrade` is the one networked surface and only
when you run it. The [network help
topic](reference/cli.md#hobereau-help) documents the posture.

## Why does a rebuild re-run an action whose files did not change?

The action key covers the typed argv, resolved settings, toolchain
fingerprint and dependency output digests ([action
keys](concepts/keys.md)). A toolchain upgrade or a settings change is
a declared-input change: the rebuild is correct, and `hobereau cache
explain` names the field that moved. If the outputs are the same
bytes, downstream actions stay cached (the early cutoff).

## Can I share a cache between macOS and Linux runners?

Yes — for actions whose inputs are identical. Keys are
content-derived and root-relative ([R0](concepts/r0.md)), so a
macOS-built output whose [toolchain fingerprint](concepts/cache.md)
matches is a valid hit for a Linux runner and vice versa; the digest
is verified on every read regardless of where the entry was produced.

## How do I find out why a build failed?

Run the failing command again with `--json`: the final JSON object
carries the diagnostic with its registered `HBR-` code, and
`hobereau explain HBR-xxxx` prints the long-form text — message,
remediation, owning crate — anywhere, without a project:

```sh
hobereau explain HBR-0902
```

The [diagnostics reference](reference/diagnostics.md) is the full
registry, generated from the registry source itself.

## What happens when a pin or an oracle disagrees with my toolchain?

Refusal, not silent divergence. The oracles pin recorded Apple-tool
behavior ([compatibility](compat.md)); a mismatch is a typed
diagnostic with the differing tuple, and the recorded fixtures carry
tool version stamps. Upgrading a tool intentionally means re-recording
the oracle — a reviewable diff.

## Does the daemon keep state between builds?

The resident daemon ([ADR 0009](adrs.md)) persists the state that
makes the no-op fast path instant: the stat cache, the key rings and
the journal sink. `hobereau doctor` reports a stale daemon socket and
`hobereau doctor --fix` cleans it safely — the probe is the daemon's
own flock, so a live daemon is never touched.

## How do I try the CLI without a real project?

The repository's fixture projects are real SwiftPM packages under
`fixtures/`. Every shell snippet on this site runs against one of them
in CI — the fixture copy, the real binary, expected exit codes:

```sh
hobereau config list
```

prints the effective configuration of the current directory: every
writable key, its value and the layer that won.
