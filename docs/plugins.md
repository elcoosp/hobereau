# Plugins — out-of-process rule providers and SDK (HM-112)

Third-party rules without unsafe code or dylib loading. A plugin is an
executable that speaks a versioned JSON-RPC protocol over stdio, declared in
`hobereau.toml` with a pinned digest, sandboxed by the trust model (HM-52),
with outputs declared and cached. There are no in-process plugins (the HM-112
fence) and no auto-download: you vendor the binary, audit it, pin its digest,
and hobereau refuses to run anything whose bytes differ from the pin.

## Declaring a plugin

```toml
[plugins.linter]
url = "tools/lint-plugin"        # a local path or file:// url only
digest = "9f2c…"                 # the pinned BLAKE3 digest (64 hex)
capabilities = ["lint"]          # the granted capability words

[plugins.linter.actions.lint-swift]
capability = "lint"
inputs = ["Sources/App.swift"]   # repo-relative declared inputs
outputs = ["build/lint-report.json"]
```

The grant list is the user-side trust decision: an action whose capability the
declaration does not grant refuses with `HBR-2204` before the plugin spawns.
The five capability words are `resource.compile`, `codegen`, `lint`,
`validate`, `settings.provide`.

`hobereau plugin add <url>@<digest>` performs the pin for you: it verifies the
binary's actual digest against the one you pass (a mismatch refuses with
`HBR-2202` — the pin is only ever a digest of an audited binary), refuses a
remote url (`HBR-2205`) and an already-declared name (`HBR-2201`), then
appends the `[plugins.<name>]` table without touching the existing manifest
bytes. `hobereau plugin list` prints the `plugin-list-v1` document.

## The protocol

One request per spawn: the executable receives the JSON-RPC request on stdin
(one line) and answers one JSON-RPC response on stdout. Two exchanges make a
build:

1. `initialize` — the host sends its protocol version (`1`) and the granted
   capability words; the plugin answers the version it speaks, its own
   version and the capabilities it provides. A version mismatch fails closed
   with the fix in the remediation (`HBR-2203`).
2. `plugin/perform` — the host sends the action name, the declared input
   tokens with their content digests, and the declared output paths; the
   plugin answers each declared output's content (`content` for UTF-8 text,
   `contentBase64` for bytes). The host materializes declared outputs into
   the worktree; a plugin that returns an undeclared path refuses
   (`HBR-2206`) — the declared-write surface holds at the protocol edge, and
   the macOS sandbox (ADR-0021) denies undeclared writes anyway.

## The trust posture

The pinned digest is checked before every spawn: a binary whose digest
differs from the declaration refuses typed (`HBR-2202`) and never executes.
Plugins run behind the same deterministic sandbox profile scripts run under
(HM-52 / ADR-0021): declared reads are the action's inputs plus the plugin
binary, declared writes are exactly the declared outputs, the network is
denied. On macOS `sandbox-exec` applies the profile; on Linux the same
decision machinery runs unwrapped (the enforcement face is macOS CI's T3).

## Graph participation and caching

A declared action is a first-class node of the build graph (`hbr_graph::Action`,
kind `plugin`), keyed under the CAS `Domain::Plugin`: the key is the preimage
over the plugin's pinned digest, the protocol version, the action name and
every declared input's content digest. An input edit or a plugin re-pin moves
the key; an unchanged build replays the cached outputs and the plugin is never
invoked (the invocation-counter property the HM-112 A2 pin encodes).

## The SDK

`hbr-plugin-sdk` gives plugin authors the protocol types, the conformance
harness, and the reference plugins:

- `hbr_plugin_sdk::harness::conformance(&spec, &driver, &root)` drives one
  binary through every protocol exchange — `binary-present`, `hello-ok`,
  `protocol-version-match`, `capabilities-declared`,
  `perform-roundtrip-<action>` — and returns a per-check report. A
  release-candidate plugin passes all checks; a failure carries the observed
  bytes honestly.
- `ref_echo` (the Rust reference plugin) passes the suite; run the
  conformance test with `cargo test -p hbr-plugin-sdk`.
- `examples/swift/ref_plugin.swift` is the Swift reference source (compile
  with `swiftc` on a macOS host; the Linux session sandbox has no swiftc and
  its conformance run rides the macOS CI).

## Diagnostics

| Code | Name | Meaning |
|---|---|---|
| HBR-2201 | plugin_manifest_invalid | a `[plugins.*]` table violates the documented shape |
| HBR-2202 | plugin_digest_mismatch | the binary's digest differs from the pinned digest |
| HBR-2203 | plugin_protocol_version | the plugin speaks a different protocol version |
| HBR-2204 | plugin_capability_ungranted | the action's capability is not granted |
| HBR-2205 | plugin_url_refused | a remote url — hobereau never auto-downloads |
| HBR-2206 | plugin_output_invalid | a response does not match the protocol schema |
| HBR-2207 | plugin_run_failed | a plugin run failed through the spawn seam |
| HBR-2208 | plugin_digest_required | a declaration without a pinned digest |
| HBR-2209 | plugin_conformance_failed | a conformance check failed |
| HBR-2210 | plugin_input_unreadable | a declared input is unreadable at key time |

`hobereau explain HBR-2202` prints the long-form text.
