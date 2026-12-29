<div align="center">
  <img src="https://cdn.jsdelivr.net/gh/elcoosp/hobereau@main/docs/logo.png" alt="hobereau logo" width="300"/>
  <p>
    <strong>A Rust-native Apple build orchestrator that proves byte-reproducible builds.</strong><br/>
    hobereau replaces <code>xcodebuild</code> with a content-addressed action graph, drives <code>swiftc</code> and <code>clang</code> directly, and links through <a href="https://github.com/elcoosp/peregrine">peregrine</a> with <code>ld64</code> as a journaled fallback. The same pipeline runs on Linux CI without Xcode and verifies cross-root byte identity with <code>hobereau verify</code>. Pre-1.0, targeting v0.1.
  </p>
  <p>
    <a href="https://github.com/elcoosp/hobereau/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/elcoosp/hobereau/ci.yml?style=flat-square&label=build" alt="CI status"/></a>
    <a href="https://github.com/elcoosp/hobereau/blob/main/Cargo.toml"><img src="https://img.shields.io/badge/rust-1.90%2B-blue?style=flat-square" alt="MSRV 1.90"/></a>
    <a href="https://github.com/elcoosp/hobereau/blob/main/LICENSE-MIT"><img src="https://img.shields.io/github/license/elcoosp/hobereau?style=flat-square" alt="License"/></a>
    <a href="https://github.com/elcoosp/hobereau/blob/main/ROADMAP.md"><img src="https://img.shields.io/badge/status-pre--1.0-orange?style=flat-square" alt="Pre-1.0"/></a>
    <a href="https://github.com/elcoosp/hobereau/blob/main/docs/ARCHITECTURE.md"><img src="https://img.shields.io/badge/docs-architecture-blue?style=flat-square" alt="Architecture docs"/></a>
  </p>
  <p>
    <a href="#quickstart">Quickstart</a> •
    <a href="#features">Features</a> •
    <a href="#how-it-works">How it works</a> •
    <a href="#usage">Usage</a> •
    <a href="#status">Status</a> •
    <a href="docs/">Docs</a>
  </p>
</div>

## How it works

hobereau turns your sources and manifest into a deterministic action graph. The graph is content-addressed: every input, toolchain probe, compile action, link action, and bundle step gets a stable key. Cache hits short-circuit; cache misses explain exactly why. The final `verify` step re-runs the pipeline from a different checkout root and proves the output bytes are identical.

```mermaid
flowchart LR
  A[Sources + hobereau.toml] --> B[Deterministic plan]
  B --> C[Compile<br/>swiftc / clang]
  C --> D[Link<br/>peregrine / ld64]
  D --> E[Bundle + sign]
  E --> F[verify<br/>cross-root byte identity]
```

The workspace is a Cargo monorepo of 34 `hbr-*` crates plus `xtask`: `hbr-graph` (DAG scheduler and cache short-circuit), `hbr-cas` (content-addressed store), `hbr-compile`, `hbr-link`, `hbr-bundle`, `hbr-sign`, `hbr-cli`, and supporting crates for diagnostics, fixtures, toolchain probing, SwiftPM/PBXProj lowering, and filesystem tokens.

## Quickstart

Requires Rust 1.90+ (the pinned toolchain is 1.99.1 via `rust-toolchain.toml`). `plan` and `doctor` run everywhere; a real `build` needs macOS with Xcode or `DEVELOPER_DIR`.

```bash
git clone https://github.com/elcoosp/hobereau
cd hobereau
cargo build --workspace
```

Inspect the deterministic plan for the bundled macOS demo:

```bash
cargo run -p hbr-cli -- plan --repo examples/hello-macos --json
```

Probe the toolchain with per-check diagnostics and `HBR` codes:

```bash
cargo run -p hbr-cli -- doctor --repo examples/hello-macos
```

`plan --json` prints the action graph as one JSON object. `doctor` reports each toolchain check as `ok`, `warn`, or `fail`.

The fake-tool integration suite proves the identical pipeline on Linux without Xcode:

```bash
cargo test -p hbr-cli
```

Run it before building the demo, or clean the demo first with
`cargo run -p hbr-cli -- clean --repo examples/hello-macos`: the suite copies
`examples/hello-macos`, so generated `build/` and `.hobereau/` state left in
that directory would be copied too.

On macOS with Xcode, run the full pipeline and prove reproducibility:

```bash
cargo run -p hbr-cli -- build --repo examples/hello-macos
cargo run -p hbr-cli -- verify --repo examples/hello-macos
```

## Features

- **Provable hermeticity.** `hobereau verify` proves cross-root byte identity (R0): same inputs, any checkout path, any host, same bytes.
- **Whole-pipeline caching.** One action graph covers compilation, linking, resources, signing, and archiving, with early cutoff and an explanation for every cache miss.
- **Cross-host reach.** Linux CI runs the pipeline with a user-supplied SDK; macOS workers handle the closed Apple tools when needed.
- **Real toolchain, explicit fallback.** Drives `swiftc` and `clang` directly, links with peregrine, and journals every fallback to `ld64`.
- **Deterministic plans.** `hobereau plan --json` emits the exact action graph before anything runs.
- **Diagnostics-first.** Every failure maps to a stable `HBR` code; `doctor` checks the toolchain before a build starts.
- **Rust-native and strict.** `unsafe_code = "forbid"` at the workspace level, pedantic Clippy enforced, and MSRV checked in CI.

## Usage

| Command | What it does |
|---|---|
| `hobereau doctor` | Probes the toolchain and reports per-check diagnostics. |
| `hobereau plan` | Emits the deterministic action graph without executing it. |
| `hobereau build` | Compiles, links, and assembles the project. |
| `hobereau link` | Runs the link stage only. |
| `hobereau verify` | Proves cross-root byte identity of the final binary (R0). |
| `hobereau clean` | Removes `/build` and `/.hobereau`. |

Global flags: `--repo`, `--json`, `--dry-run`, `--verbose`, `--ci`, `--jobs`, `--linker auto|peregrine|ld64`, `--verify-cas true|false`, `--chaos [SEED]`, and `--unstable <FEATURE>`.

```bash
# Dry-run a build: print the plan instead of executing it
cargo run -p hbr-cli -- build --dry-run --repo examples/hello-macos

# Force the peregrine linker backend
cargo run -p hbr-cli -- build --linker peregrine --repo examples/hello-macos

# Re-execute cache hits and compare digests
cargo run -p hbr-cli -- build --verify-cas true --repo examples/hello-macos
```

Runnable examples for each milestone live in the crate sources. See `cargo run -p xtask --example plan_v2`, `cargo run -p hbr-cas --example cas_roundtrip`, and the other examples listed in the repository README.

## Benchmarks

Head-to-head against `swift build` and `xcodebuild` on the same corpus, the
runners interleaved inside each repeat so machine drift cancels out. Median of
5 runs, Apple M4 / macOS 26.6.2 / Xcode 26.4 (17E192) / Swift 6.3, 24-module
SwiftPM corpus (2026-12-24):

| scenario | hobereau | swift build | xcodebuild |
|---|---|---|---|
| clean | 12.36 s | 10.55 s | 15.47 s |
| no-op | 0.03 s | 0.78 s | 2.71 s |
| body-edit | 0.57 s | 0.86 s | 2.78 s |
| interface-edit | 0.73 s | 1.06 s | 3.40 s |
| link-only | 0.03 s | 0.71 s | 1.64 s |

We lose the clean build: `swift build` is ~15 % faster from cold, because
hobereau pays for its own planning and content-addressing pass. Every warm
scenario is faster, and `link-only` is dominated by doing nothing at all.

Reproduce it (the corpus is generated, not checked in):

```
python3 bench/compare/gen_corpus.py /tmp/corpus24
for s in clean no-op body-edit interface-edit link-only; do
  python3 bench/compare/run_matrix.py /tmp/corpus24 "$s" 5
done
```

Every published number — these and the microbenchmarks — is in
[`docs/CLAIMS.md`](docs/CLAIMS.md) with its script and its `bench/ledger.jsonl`
row; `cargo xtask docs-check` fails if a claim has no script and no ledger row.

## Status

> [!NOTE]
> hobereau is pre-1.0 and targeting v0.1. The plan of record is [`ROADMAP.md`](ROADMAP.md), with 129 milestones across 11 releases. Architecture v2 is in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md); one machine-readable file per milestone is in [`milestones/`](milestones/).

> [!TIP]
> You do not need a Mac to validate the pipeline. The test suite runs on Linux with fake tools and exercises the same CLI, graph, cache, and verify stages.

## Learn more

- [Ship iOS from Linux](docs/linux-ship.md) — the Linux-only ship path: host requirements, the staged pipeline, the cross-host identity gate.
- [Architecture v2](docs/ARCHITECTURE.md) — normative design, product thesis, and non-goals.
- [Roadmap](ROADMAP.md) — milestones, dependency order, and risk register.
- [Milestone files](milestones/) — one file per milestone with machine-readable front matter.
- [Examples](examples/hello-macos) — the minimal SwiftPM macOS app used in the quickstart.
