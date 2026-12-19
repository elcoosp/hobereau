# Ship on Linux

The v0.7 train made the Linux host a first-class build host: with a
user-supplied SDK, the same plan that builds on macOS builds on Linux,
byte-identically (see [R0](../concepts/r0.md)).

## What runs where

- **Import, plan, cache, doctor, explain, journal tooling** — pure
  Rust, no Apple tools needed; this is the majority of the surface and
  everything a Linux CI runner needs to cache and audit builds.
- **Compile, link, resource compilation, bundling** — the toolchain
  surfaces. On Linux they drive the user-supplied SDK through the same
  argv factories (the tool invocations are the same
  [content keys](../concepts/keys.md), so a Linux runner and a macOS
  workstation share cache entries for identical inputs).
- **The Linux-only ship path** — packaging and the host resource
  census (`hobereau doctor --host linux`) run on Linux without any
  Apple tool present.

## Check a Linux host

```sh
hobereau env
```

prints the resolved environment document (schema-versioned, zero
spawns): the toolchain paths the policy whitelist sees, the cache
location and the daemon state. The doctor is the deeper census — on a
Linux host it reports the resource limits against the limits registry
and every tool it cannot find, with the remediation text
([diagnostics reference](../reference/diagnostics.md)) for each.

## Install

The install script pins the release artifact for the host
architecture and verifies the `SHA256SUMS` manifest before replacing
the binary:

```text
curl -fsSL https://raw.githubusercontent.com/elcoosp/hobereau/main/install.sh | sh
```

The upgrade surface is the same contract at runtime — `hobereau
upgrade` checks, `hobereau upgrade --apply` replaces the running
binary atomically. Nothing downloads unless you run it.
