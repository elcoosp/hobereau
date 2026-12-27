# CLAIMS — every published performance number, with its script and its ledger row

Every number below cites the script that measures it (repo-relative) and the
row in `bench/ledger.jsonl` that recorded it (HM-65 A1: "Every number in
docs/CLAIMS.md has a script path and a ledger row; the docs check fails
otherwise."). `cargo xtask docs-check` enforces the contract on every PR and
`cargo xtask bench claims` reports it standalone. The rows below were recorded
by the session-51 criterion runs on the agent sandbox (Linux x86_64, rustc
1.99.1, sample_size 10; the medians and their provenance ride each ledger
row) — re-run the scripts to refresh them on pinned hardware.

| claim | value | script | ledger row |
|---|---|---|---|
| pack append of 100k small blobs (median) | 268 ms | crates/hbr-cas/benches/pack.rs | cas-pack-append-100k-wall-ms |
| v1 loose store put of 100k small blobs (median) | 30.3 s | crates/hbr-cas/benches/pack.rs | cas-loose-put-100k-wall-ms |
| pack random-access read of 100k small blobs (median) | 235 ms | crates/hbr-cas/benches/pack.rs | cas-pack-get-100k-wall-ms |
| v1 loose store read of 100k small blobs (median) | 525 ms | crates/hbr-cas/benches/pack.rs | cas-loose-get-100k-wall-ms |
| pack append speedup over the loose store, 100k small blobs | 113x | crates/hbr-cas/benches/pack.rs | cas-pack-vs-loose-append-speedup |
| pack read speedup over the loose store, 100k small blobs | 2.2x | crates/hbr-cas/benches/pack.rs | cas-pack-vs-loose-get-speedup |
| daemon no-change fast path: warm daemon hit (median) | 504 ns | crates/hbr-daemon/benches/noop.rs | noop-warm-daemon-hit-wall-ns |
| daemon no-change fast path: cold CLI hit (median) | 84.8 us | crates/hbr-daemon/benches/noop.rs | noop-cold-cli-hit-wall-ns |
| body-edit — hobereau (median of 5 interleaved runs) | 0.57 s | bench/compare/run_matrix.py | compare-body-edit-hobereau-wall-ms |
| body-edit — swift (median of 5 interleaved runs) | 0.86 s | bench/compare/run_matrix.py | compare-body-edit-swift-wall-ms |
| body-edit — xcodebuild (median of 5 interleaved runs) | 2.78 s | bench/compare/run_matrix.py | compare-body-edit-xcodebuild-wall-ms |
| clean — hobereau (median of 5 interleaved runs) | 12.36 s | bench/compare/run_matrix.py | compare-clean-hobereau-wall-ms |
| clean — swift (median of 5 interleaved runs) | 10.55 s | bench/compare/run_matrix.py | compare-clean-swift-wall-ms |
| clean — xcodebuild (median of 5 interleaved runs) | 15.47 s | bench/compare/run_matrix.py | compare-clean-xcodebuild-wall-ms |
| interface-edit — hobereau (median of 5 interleaved runs) | 0.73 s | bench/compare/run_matrix.py | compare-interface-edit-hobereau-wall-ms |
| interface-edit — swift (median of 5 interleaved runs) | 1.06 s | bench/compare/run_matrix.py | compare-interface-edit-swift-wall-ms |
| interface-edit — xcodebuild (median of 5 interleaved runs) | 3.40 s | bench/compare/run_matrix.py | compare-interface-edit-xcodebuild-wall-ms |
| link-only — hobereau (median of 5 interleaved runs) | 0.03 s | bench/compare/run_matrix.py | compare-link-only-hobereau-wall-ms |
| link-only — swift (median of 5 interleaved runs) | 0.71 s | bench/compare/run_matrix.py | compare-link-only-swift-wall-ms |
| link-only — xcodebuild (median of 5 interleaved runs) | 1.64 s | bench/compare/run_matrix.py | compare-link-only-xcodebuild-wall-ms |
| no-op — hobereau (median of 5 interleaved runs) | 0.03 s | bench/compare/run_matrix.py | compare-no-op-hobereau-wall-ms |
| no-op — swift (median of 5 interleaved runs) | 0.78 s | bench/compare/run_matrix.py | compare-no-op-swift-wall-ms |
| no-op — xcodebuild (median of 5 interleaved runs) | 2.71 s | bench/compare/run_matrix.py | compare-no-op-xcodebuild-wall-ms |
