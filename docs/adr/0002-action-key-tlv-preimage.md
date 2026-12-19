# ADR-0002 — `ActionKey` preimage is tagged binary TLV, not JSON (D2)

Status: accepted (HM-03, decision D2). The v1 contract built the ActionKey
preimage as canonical JSON (v1 §5.2); that is slow for large input sets and
fragile across float formatting, Unicode escaping and map ordering. Decision:
the preimage is a tagged binary TLV encoding with typed `ArgToken`s
(`Lit | Path | Cas | OutputSlot`) over domain, schema version, toolchain and
SDK fingerprints, argv tokens and sorted `(PathToken, Digest)` inputs (HM-09);
JSON exists only as the human-facing `explain` rendering. Consequences: the
current `hbr-cas` key builder is refactored in HM-09, the key format string
`hbr:v1:<domain>:<blake3-hex>` is unchanged, and old keys are invalidated by
a schema-version bump — acceptable because no persisted cache has shipped.
