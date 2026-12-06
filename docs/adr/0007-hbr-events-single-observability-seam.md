# ADR-0007 — `hbr-events` is the single observability seam (D7)

Status: accepted (HM-03, decision D7). v1 defined an NDJSON journal schema
inline in `hbr-graph` (v1 §9), so every consumer of build events had to parse
graph-private types. Decision: a dedicated `hbr-events` crate (HM-11) owns
one versioned, append-only event schema with unknown fields preserved, and
the journal becomes merely its NDJSON sink; `--json`, TUI, BSP progress, CI
annotations, Perfetto export and the MCP server all consume the same model
(principle P7). Consequences: the v1 journal schema migrates into
`hbr-events` at HM-11; the schema stays additive and versioned once frozen.
