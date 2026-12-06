# ADR-0015 — MSRV: claimed 1.90 is verified by gate G7 or re-pinned to the tested value

Status: accepted (HM-03, decision recorded per the HM-03 risk table). The
workspace claims `rust-version = "1.90"` while `rust-toolchain.toml` pins
1.99.1, and finding F13 noted the missing MSRV job. Decision: gate G7 runs
`cargo +<rust-version> check --workspace --all-targets` — the toolchain is
derived from the manifest by `xtask` so the claim and the gate cannot drift —
and CI runs the same command as a dedicated MSRV job. If the claimed MSRV
ever stops compiling, the ADR prescribes re-pinning `rust-version` to the
tested value (or removing the claim), never widening the gap silently.
