# Scale — planning stays proportional

HM-122 keeps planning and scheduling proportional to what a build
touches. Three levers landed behind the normal commands; none of them
change what a small project does.

## Planning for one target loads only its closure

`hobereau plan --target App` (and `hobereau build --dry-run --target App`)
re-root the plan at the target's transitive dependency closure: the
manifest's declared edges are read for every target (one in-memory
transform of the parsed manifest), but the per-target materialization —
the source-tree walk — runs only for the closure. The report carries the
instrumented count:

```json
"load": { "available": 10000, "loaded": 11 }
```

A request naming an undeclared target refuses with `HBR-3207`
(`scale_target_unknown`); `hobereau list` names the declared targets.
`build --target` carries the same closure semantics over the workspace's
resolved edges.

## The interned scheduling arena

The scheduler interns the graph's action ids once into dense `u32` slots
(`hbr_graph::IdTable`) and the whole engine — ready queue, planning
arena, per-action state — indexes the slots. Static slots intern in
lexicographic order, so slot order is id order: the deterministic
schedule (highest critical path first, ties by smallest id) is unchanged.
The allocation-count bench in `crates/hbr-graph/tests/hm122_pins.rs`
shows at least twice as few allocations as the string-keyed shape at
equal schedule output (the counts are asserted in the pin test — the
ledger-backed claim discipline does not apply to an allocation-count
assertion, not a wall-clock speedup).

## The peak-RSS budget

`examples/scale_graphs.rs` plans one million actions through the arena
walk and reports the process's peak resident set. The recorded row
(`plan-peak-rss-1m-actions-bytes`) and its budget
(`plan-peak-rss-1m-actions`) live in `bench/ledger.jsonl` and
`bench/slo.toml`; `cargo xtask bench slo` holds planning one million
actions to the recorded ceiling.

## Incremental re-plan

`hobereau build --target App` owns the re-plan state: it stores a BLAKE3
fingerprint per loaded target (identity, sources, resources, settings)
under `.hobereau/state/plan-fingerprints.v1.json`. The next build diffs
the fresh fingerprints, walks the dependents edges and re-plans exactly
the edited targets plus their transitive dependents — the build report
names the instrumented counts (the plan dump itself stays pure and
byte-stable across runs, per HM-12 A4):

```json
"incremental": { "stored": true, "changed": 1, "touched": 2, "skipped": 3 }
```

## The synthetic scale generator

`cargo xtask gen-monorepo --out DIR --targets N --closure N [--files K]`
writes the deterministic synthetic monorepo the pins and the RSS runner
measure over: one package declaring N targets, a leaf `app` depending on
N-closure libraries, the rest independent fillers. Deterministic bytes —
the same spec renders the same manifest at any root.
