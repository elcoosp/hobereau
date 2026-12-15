# The profiling flow (HM-95)

Performance profiling landed with HM-95: `hbr-device` wraps `xctrace`
(the command-line front end of Instruments) and converts its Time
Profiler data to speedscope. This entry is the user-facing summary; the
architecture stays in `docs/ARCHITECTURE.md` and the plan in
`milestones/HM-95.md`.

## What it does

A profiling run is one plan: the record plan names the template (the
name or path `--template` takes), the output trace, the optional device
(name or UDID), the optional time limit and append-run, and the target —
launch the program with its argument list, or attach the running process
by pid or name. The plan spells the man page's documented argv exactly:
`--template` and `--output` first, the optional `--device`,
`--time-limit` and `--append-run`, and `--launch -- <program> [args...]`
LAST (the man page requires `--launch` as the invocation's final
option); attach rides `--attach <pid-or-name>` and never mixes with
launch. Every spawn rides the sanctioned `hbr-exec` `ToolDriver` seam
(the real spawn on macOS, the scripted fake at the test lane, a typed
refusal where the tool is absent).

The template listing is the authority: `xcrun xctrace list templates`
returns the names the host carries (Instruments' bundled templates,
installed `.instrument` packages, Application Support), and a record
against an unknown name refuses typed — `HBR-1627` — with every
available template listed in the diagnostic's detail. A missing
instrument (no xctrace on the host) refuses `HBR-1625`; a failing verb
carries the tool's captured diagnostics in `HBR-1626`.

## The speedscope export

The recorded trace exports through the documented XPath —
`/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]` — and
the export parses one sample per `<row>`: the `sample-time` text in
nanoseconds (relative to the recording's start), the thread with its
`tid`, the process reference resolved through the originals (the
reference-node convention), the weight (direct, original or referenced),
and the backtrace. Since Xcode 14.3 the backtrace carries symbolicated
`<frame name addr>` elements; pre-14.3 rows carry raw
`<text-addresses>`, which the `SymbolMap` (the address→symbol table
from the HM-48 dSYM action's product) resolves — an address with no
entry renders as its hex form, never dropped.

The conversion emits the speedscope file format: one sampled profile per
thread (deterministic `(pid, tid)` order), the stacks root-first (the
export's leaf-first backtraces reverse — the collapsed-stack convention
speedscope's own importers align with), weights in nanoseconds (a row
without a weight falls back to the gap to the thread's next sample —
the sampling interval), and the `$schema` marker pins
`https://www.speedscope.app/file-format-schema.json`. The validator is
the schema gate: the frame pool, the samples/weights length agreement,
the frame indices inside the pool, the value-unit enum, and the
end-value window — the converter refuses to emit anything its own
validator would fail (`HBR-1629`).

## Where to look

- `crates/hbr-device/src/xctrace.rs` — the argv planning, the verb
  runner, the template listing and the typed refusals.
- `crates/hbr-device/src/profile.rs` — the export reader (the minimal
  XML subset the shape needs), the symbolication map, the converter and
  the validator.
- `crates/hbr-device/examples/xctrace_plan.rs` — the runnable demo
  (fakes on Linux): the three record plans, the template refusal, the
  export → speedscope conversion.
- `fixtures/device/xctrace-time-profile.xml` +
  `fixtures/device/xctrace-provenance.md` — the recorded-shape fixture
  and its field-by-field sources (honesty note included: the fixture is
  the documented shape from published sources, not a local capture —
  no macOS host exists here).
