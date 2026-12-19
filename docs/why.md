# `hobereau why` II — causal explain and cache-miss diagnosis (HM-109)

Hermeticity debugging as a feature: why did this rebuild, why did this
miss. Everything the commands answer comes from the evidence the build
already wrote — the per-repo state (`.hobereau/state/graph.v1`, HM-15)
and the build journals (`<cache>/journals/*.ndjson`, ADR-0007). No
command needs a running build; all five answer from recordings.

## The transitive causal chain — `hobereau why <target|file|action>`

The forward form keeps the HM-31 answer (the matched actions plus their
dependency closure, each with its key, output digest, cached verdict and
rebuild reason) and adds the **`chain`** object (HM-109 A1): the causal
walk from the queried action THROUGH the cutoff boundaries to the root
cause.

```console
$ hobereau why swiftc:app --json
{
  "command": "why",
  "query": "swiftc:app",
  "actions": [ ... ],
  "chain": {
    "start": "swiftc:app",
    "boundary_path": ["swiftc:app", "clang:lib"],
    "root_reason": "input_changed",
    "first_changed_input": {
      "token": "@repo/src/lib.c",
      "old_digest": "851ccfc4…",
      "new_digest": "de8a6176…"
    },
    "explanation": "swiftc:app re-ran through the cutoff boundaries swiftc:app -> clang:lib; the root cause is its input @repo/src/lib.c changed (851ccfc4… -> de8a6176…)"
  }
}
```

`swiftc:app`'s own inputs are unchanged — it re-ran because
`clang:lib`'s output digest moved (`dep_output_changed`), and
`clang:lib` re-ran because its input `@repo/src/lib.c` changed
(`input_changed`, the token and BOTH digests). The walk follows the
`dep_output_changed` edges (bounded, cycle-safe) and stops at the first
changed input — the root cause of the whole rebuild — or at the first
terminal reason (`first_build`, `forced`, `cache_miss`, `argv_changed`,
`toolchain_changed`, `manifest_miss`) that names no input.

## Why-not — `hobereau why <query> --not`

The inverse question: why did this NOT rebuild. Each matched action's
LATEST recorded verdict:

```console
$ hobereau why swiftc:app --not --json
{
  "command": "why",
  "not": true,
  "query": "swiftc:app",
  "matched": true,
  "actions": [
    { "action": "swiftc:app", "verdict": "cached", "tier": "local",
      "key": "hbr:v1:swiftc:363d…", "reason": null }
  ],
  "explanation": "the latest recorded verdict per matched action; …"
}
```

`cached` names the serving tier (`local`/`remote`) and the key that
matched — nothing the key covers changed, so nothing re-ran. An executed
action answers `ran` with its recorded reason. An unmatched query
answers `matched: false` honestly: no recorded build ever ran anything
matching it. (The forward form keeps `HBR-0907` for an unmatched query;
`--not` treats the absence as the answer.)

## The cache-miss doctor — `hobereau cache doctor`

Every executed two-level action journals its typed key preimage (the
hbr-cas `explain` rendering) right after its `action_start` — the HM-109
`key_preimage` event. The doctor folds those events into a bounded ring
per action id (the last 8 preimages; the row's risk mitigation) and
answers:

- **A2 — which field moved?** For every action id whose consecutive
  recorded keys differ, both renderings are reconstructed into typed
  `KeyPreimage`s — each must hash to exactly the key its event carries
  (otherwise `HBR-0921`, the doctor refuses to diff a rendering it
  cannot reconstruct) — and the differing field is named through the
  REAL `KeyPreimage::explain_diff`, in the A.6 canonical field order
  (`schema_version`, `domain`, toolchain, SDK, `argv[i]`,
  `inputs[<token>]`, `settings[<key>]`, `dep_outputs[<action>#<slot>]`).
- **A4 — is anything leaking?** Every recorded rendering is scanned for
  absolute-path leakage: an argv literal or a setting value that renders
  as an absolute path (`/…` or `~…`) is the typed finding `HBR-0920`,
  reported with the argv index (or the setting key). The typed tokens
  (`PathToken`, CAS digests, dep-output digests) cannot carry an
  absolute path by construction; the scan exists for the free-text
  shapes a producer can still smuggle through a `Lit` element or a
  setting.

A diagnosis with leaks exits 1; a clean scan exits 0. A differing
preimage field between consecutive keys is the NORMAL miss shape — the
doctor names it, it does not fail it.

## diff-builds — `hobereau diff-builds A B`

The build-to-build differ over journals (HM-109 A3). `A` and `B` are
build ids (journal file stems under the configured cache directory); a
missing journal refuses `HBR-0922`. Each journal folds into one record
per action id (latest key, latest reason, latest executed duration,
latest verdict) and the folds compare by sorted action id:

```console
$ hobereau diff-builds hm109-a hm109-b --json
{
  "command": "diff-builds",
  "a": "hm109-a",
  "b": "hm109-b",
  "identical": false,
  "added":   [ { "action": "scan:app",   "verdict": "ran", "reason": { "kind": "first_build" }, "dur_ms": 0 } ],
  "removed": [ { "action": "clang:extra", "verdict": "ran", "reason": { "kind": "first_build" }, "dur_ms": 0 } ],
  "changed": [
    { "action": "clang:lib", "key_a": "hbr:v1:clang:2da6…", "key_b": "hbr:v1:clang:6189…",
      "verdict_a": "ran", "verdict_b": "ran",
      "reason": { "kind": "input_changed", "token": "@repo/src/lib.c", "old_digest": "851c…", "new_digest": "de8a…" },
      "dur_ms_a": 0, "dur_ms_b": 0 }
  ]
}
```

A difference exits 1 (diff(1) semantics, like the artifact `diff`);
identical builds exit 0. Durations are the recorded `action_end` values
of that build.

## New diagnostics (append-only registry)

| Code | Name | Meaning |
|---|---|---|
| `HBR-0920` | `preimage_leak` | an absolute path inside a recorded key preimage (the finding names the argv index or setting key) |
| `HBR-0921` | `preimage_unparsable` | a recorded rendering does not reconstruct to its key — refused, never guessed |
| `HBR-0922` | `build_journal_unrecorded` | diff-builds named a build id no journal records |
| `HBR-1110` | `preimage_invalid` | a `key_preimage` event payload is not a valid explain object (the journal read side refuses) |

## Event schema change (additive)

`key_preimage` is a new native journal kind: `Event::KeyPreimage {
action_id, key, preimage }`, emitted by the scheduler on the run path
right after its `action_start`, only for actions that expose a preimage
(single-level keys have none observable behind the HM-13 seam). The
payload is the hbr-cas `explain` rendering; a non-object payload refuses
`HBR-1110` at the read side. Older journals simply never carry the kind;
every consumer that folds unknown kinds keeps working unchanged.
