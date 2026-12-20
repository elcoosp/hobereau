# The performance gate (HM-121)

The SLO budgets landed with HM-121: `hbr-bench` holds the pinned runner
to recorded budgets and bisects recorded series. This entry is the
user-facing summary; the architecture stays in `docs/ARCHITECTURE.md`
and the plan in `milestones/HM-121.md`.

## What it does

The budgets live in the versioned `bench/slo.toml` (schema
`bench-slo-v1`): one `[[budget]]` per measured claim, each citing the
`bench/ledger.jsonl` row that backs it (the HM-65 ledger is the evidence
store — a budget without a recorded row is not in the file, per the
FENCE), the metric, the ceiling, the tolerance (the noise control: a
recorded value is a failure only beyond `budget × (1 + tolerance)`) and
the minimum sample count the noise policy requires before a verdict is
trusted. A row recorded off the pinned runner (`pinned_runner` in the
file) never satisfies a budget, and a thin sample set refuses instead
of passing — both non-blocking verdicts until the pinned lane is stable,
while only the exceedance blocks CI: `cargo xtask bench slo` evaluates
every budget on every PR (the Linux CI `bench-gate` job runs it after
the instruction gate), `--strict` additionally fails the non-blocking
verdicts once the lane is stable.

## The bisect

`cargo xtask bench bisect <claim>` replays a recorded series: the
ledger rows of one claim that carry the additive `commit` field, in
file order. It takes the ceiling from the budget naming the claim,
binary-searches the first crossing and verifies the result against a
linear scan — a non-monotone series (the bisect disagrees with the
verifier) refuses typed (`HBR-2713`) instead of naming a guessed
commit. The recorded rows are the replay test: nothing is re-measured.

## The speedup audit

Every published speedup must map to a ledger row recorded on the
pinned runner: the `docs/CLAIMS.md` speedup rows through their ledger
cell (the HM-65 contract, now pinned to the runner identity), and a
speedup in `README.md` or any other `docs/` page through a
`(ledger: <claim>)` citation on the same line. The audit rides `cargo
xtask bench slo` and fails on the first unmapped number (`HBR-2714`).

## Recording a budget

A budget's row is recorded by the measurement script the row cites —
`crates/hbr-bench/examples/perf_hw_gates.rs` carries the startup and
binary-size modes:

```console
$ cargo run -p hbr-bench --example perf_hw_gates -- --measure-startup \
    target/release/hobereau --version --samples 5 --record \
    --binary target/release/hobereau
```

The real mode spawns the named command five times, measures the wall
time to the first output byte (median/MAD over the samples), and — with
`--record` — appends the hardware ledger rows with the full machine
stamps. The default mode (no arguments) is the fake-lane demo, safe on
any host. Once the row exists, add the `[[budget]]` entry citing its
claim; the file is append-only like the ledger.
