# ADR-0001 — `ToolDriver`, `RealDriver` and `EnvPolicy` live in `hbr-exec` (D1)

Status: accepted (HM-03, decision D1). The v1 plan put the `ToolDriver` trait
in `hbr-fixtures`, which made the production crate `hbr-toolchain` depend on
the test-support crate (audit finding F11) — production depending on test
support is inverted and blocks publishing the production crates. Decision:
a new production crate `hbr-exec` (first milestone HM-07) owns `ToolDriver`,
`RealDriver`, process-group control and the `EnvPolicy` whitelist;
`hbr-fixtures` keeps only `FakeDriver` and the deterministic builders and
becomes a dev-dependency of every consumer (HM-08). Consequences: the v1
`hbr-fixtures::ToolDriver` seam is torn down and re-pointed at `hbr-exec` in
HM-07/HM-08; until then the v1-shaped dependency edge
`hbr-toolchain -> hbr-fixtures` remains a tracked defect, not a model.
