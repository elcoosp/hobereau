# ADR-0008 — the platform model is first-class (D8)

Status: accepted (HM-03, decision D8). v1 baked a macOS-arm64-only assumption
into the model and fences (finding F16), which would force a model rewrite in
v0.4. Decision: `hbr-model` carries platforms (iOS, tvOS, watchOS, visionOS,
Catalyst) and simulator/device destinations as data from the start (HM-66),
while release fences still forbid non-macOS build paths before v0.4 — the
model is expressive early, the behavior is gated. Consequences: importers and
product lowering keep platform fields populated; the macOS-only fence lifts
per release train, not per code shape.
