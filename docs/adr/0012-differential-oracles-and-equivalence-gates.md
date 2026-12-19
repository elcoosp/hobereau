# ADR-0012 — differential oracles with ratchets; equivalence gates for fast paths (D12)

Status: accepted (HM-03, decision D12). v1 proved reproducibility only against
its own double-build (R0). Decision: behavior parity with Xcode is measured by
differential oracles — recorded `xcodebuild`/Swift Build outputs for settings
(HM-39) and tool argv (HM-40) — with ratchet files whose known-gap set can
only shrink, and every fast path (cache, incremental, resident, remote) is
gated on byte-identity with the slow path (principle P3). Consequences: new
unsupported settings/flags enter through a ratchet row plus a typed
diagnostic (P2), never by silence, and CI grows oracle jobs only after the
macOS corpus lands (HM-33).
