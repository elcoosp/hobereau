# Action keys

Every action in the plan graph is identified by a content-derived key:

```text
hbr:v1:<domain>:<blake3-hex>
```

The `<domain>` names the producer (`swiftc`, `ld64`, `actool`, …) and
the digest covers the declared inputs: the typed argv, the sorted input
file digests, the resolved settings, the toolchain fingerprint and the
dependency output digests. Because the key is content-derived, two
checkouts that agree on inputs agree on keys — that is what makes the
[remote cache](../howtos/remote-cache.md) safe.

`hobereau why <key>` renders the preimage behind one key: the field-by-
field breakdown that hashed into it. `hobereau cache explain` walks the
ring of consecutive key preimages per action and names the differing
field — the answer to "why did this action rebuild".

## Early cutoff

Dependents are keyed by dependency *output* digests, not by the
dependency's run: if an upstream action re-runs and produces the same
bytes, downstream keys are unchanged and the downstream actions stay
cached. The journal records the decision as an `action_reason` event
(`dep_output_changed` with the old and new digests, `input_changed`
with the token, `argv_changed`, `toolchain_changed`); the full list of
kinds lives in the [events reference](../reference/events.md).

Keys never contain wall-clock time, absolute paths, hostnames or
usernames — the preimage renderer is the audit surface for that
promise, and the HM-109 tests pin it.
