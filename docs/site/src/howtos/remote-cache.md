# Remote cache

A remote cache shares verified action outputs across machines and CI
runners. It is safe for exactly one reason: hits are keyed by content
([action keys](../concepts/keys.md)) and verified against their digest
on every read — a poisoned entry does not validate and never lands.

## Configure

The cache settings live in the layered configuration (the
[configuration reference](../reference/config.md) lists every key and
its winning layer): `link.backend` selects the linker, `cache.dir` the
local store. The remote backend endpoints ride the manifest's cache
section and the environment the
[§6 policy](../concepts/hermeticity.md) whitelists — credentials never
enter a key or a journal line.

## Warm a runner

```text
hobereau plan --json > hobereau-plan.json
hobereau cache prefetch --plan hobereau-plan.json
```

Downloads the plan's action keys in parallel (bounded by `--jobs`),
verifies every entry as an `OutputManifest`, and promotes it into the
local tier. A runner that prefetches before building spends its first
run on the actions nobody has run before. Both commands probe the host
toolchain first, so they run on a toolchain host — the prefetch itself
is pure cache I/O and needs no Apple tool.

## The reference server

The `hbr-casproxy` reference implementation of the cache protocol runs
in-process for tests and as a standalone server for small teams; the
REAPI-compatible service (the v0.7 train) is what large CI fleets
point at. Journal events record which tier served each hit —
`cache_hit` with `tier: "local"` or `tier: "remote"` — so a cache
audit is a journal read, not a guess.

## The Xcode compile-cache proxy

For teams that stay on `xcodebuild`, `hbr-casproxy` speaks Xcode's own
LLVM compilation-cache remote protocol over a local Unix socket, backed
by the same `hbr-cas` store. Run the daemon with
`hobereau cas serve --socket <path>`, print the `COMPILATION_CACHE_*`
build settings with `hobereau xcode-env`, and build twice: the second
clean build reports the compile-cache hits the proxy served (proven on
Xcode 26.4). See [the casproxy entry](../../../../casproxy.md) for the
storage, GC and quota notes.
