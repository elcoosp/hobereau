# Head-to-head comparison harness

`gen_corpus.py` writes a 24-module SwiftPM corpus (Module 1 → 23 with a
branching graph and three files per module); `run_matrix.py` times one
scenario across **hobereau**, **swift build** and **xcodebuild**, running
the three runners back to back inside each repeat so machine drift cancels
out, and printing `scenario,runner,iteration,wall_ms,load1`.

```
python3 bench/compare/gen_corpus.py /tmp/corpus24
for s in clean no-op body-edit interface-edit link-only; do
  python3 bench/compare/run_matrix.py /tmp/corpus24 "$s" 5
done
```

Scenarios: `clean` (cold build with no cache), `no-op` (rebuild,
everything cached), `body-edit` (one leaf source changed),
`interface-edit` (one module's public API changed), `link-only` (one
module's object is unchanged, the link must rerun).

The 2026-12-24 run (Apple M4, macOS 26.6.2, Xcode 26.4 build 17E192,
Swift 6.3) is recorded in `bench/ledger.jsonl` (`compare-*-wall-ms` rows)
and `docs/CLAIMS.md`.
