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

## 2026-12-29 — ABBA run on a loaded host

Same corpus, Apple M4, macOS 26.6.2, Xcode 26.4 (17E192), Swift 6.3, but the
machine was busy (1-minute load 8.2 → 30.1, recorded per sample): the runners
were interleaved ABBA — `hobereau swift xcodebuild` then
`xcodebuild swift hobereau`, 3 repeats each, 6 samples per runner per scenario.
Medians, with the load caveat that absolute numbers only mean something on a
quiet host:

| scenario | hobereau | swift build | xcodebuild | xcodebuild/hobereau |
|---|---|---|---|---|
| clean | 9.66 s | 16.19 s | 19.79 s | 2.0× |
| no-op | 26 ms | 1.69 s | 2.74 s | 105× |
| body-edit | 0.51 s | 1.35 s | 3.16 s | 6.2× |
| interface-edit | 0.29 s | 0.85 s | 3.16 s | 11× |
| link-only | 26 ms | 0.95 s | 2.58 s | 99× |

The comparative claim (hobereau ahead of both competitors in every scenario)
holds under load; the absolute medians are inflated by the load and must not
replace the quiet-host rows in `bench/ledger.jsonl`.

```
for s in clean no-op body-edit interface-edit link-only; do
  python3 bench/compare/run_matrix.py /tmp/corpus24 "$s" 3 hobereau swift xcodebuild
  python3 bench/compare/run_matrix.py /tmp/corpus24 "$s" 3 xcodebuild swift hobereau
done
```
