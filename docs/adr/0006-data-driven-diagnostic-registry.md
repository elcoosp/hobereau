# ADR-0006 — the diagnostic registry becomes data-driven with blocks (D6)

Status: accepted (HM-03, decision D6). The crate-to-range table is hard-coded
in `hbr-diag/registry.rs` (finding F9), so every new crate edits `hbr-diag`;
`Diagnostic` has no severity, spans, notes or fix-its (finding F10), so
doctor/parser/journal diagnostics cannot be expressed. Decision: HM-06 moves
block ownership into `registry.toml` itself, generates constants and
templates from the registry, and extends `Diagnostic` with severity, spans,
notes and fix-its plus SARIF 2.1.0 and LSP renderers. Consequences: the
provisional `10xx` xtask block recorded in the registry header by HM-03 is
subsumed by the data-driven blocks, and the append-only contract (codes never
renumbered or reused) is unchanged.
