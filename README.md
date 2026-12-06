# hobereau

A Rust-native build orchestrator for Apple platforms: hobereau replaces
`xcodebuild`/XCBuild with a hermetic, content-addressed action graph, drives
Apple's open-source compilers (`swiftc`, `clang`) directly, and links through
[peregrine](https://github.com/elcoosp/peregrine) — a deterministic,
verifier-first Mach-O linker — with Apple `ld64` as an explicit, journaled
fallback.

Status: pre-1.0, targeting v0.1. The plan of record is [ROADMAP.md](ROADMAP.md)
(Architecture v2 lives in [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md), the
superseded v1 in
[docs/archive/ARCHITECTURE-v1.md](docs/archive/ARCHITECTURE-v1.md)); one
machine-readable file per milestone is in [milestones/](milestones/).

## Development

The workspace is a Cargo monorepo (`crates/hbr-*`, plus the `xtask` repo
automation crate), pinned to Rust 1.99.1 via `rust-toolchain.toml`. The full
test suite runs on Linux without Xcode (fake-tool integration tests;
real-toolchain corpus tests are opt-in and never required).

```sh
cargo build --workspace
cargo test --workspace --all-features
cargo test --workspace --benches
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings -W clippy::pedantic
cargo xtask gates        # G0-G7, exactly what CI runs, stops at first failure
cargo xtask docs-check   # validates milestones/ against the ROADMAP index
```

Examples are runnable demos of each milestone's capability:

```sh
cargo run -p xtask --example plan_v2
cargo run -p hbr-diag --example diag_render
cargo run -p hbr-fs --example fs_tokens
cargo run -p hbr-cas --example cas_roundtrip
cargo run -p hbr-graph --example graph_diamond
cargo run -p hbr-fixtures --example fake_compile
cargo run -p hbr-toolchain --example doctor_fake
cargo run -p hbr-pbxproj --example pbxproj_dump
cargo run -p hbr-swiftpm --example spm_lower
cargo run -p hbr-compile --example compile_fake_app
cargo run -p hbr-link --example link_double
cargo run -p hbr-bundle --example bundle_hello
cargo run -p hbr-sign --example reseal_demo
```

## Quickstart: the `hobereau` CLI (HM-12)

The `hobereau` binary (crate `hbr-cli`) wires the full pipeline: doctor /
plan / build / link / verify / clean over the §7 surface. The demo app
lives in [`examples/hello-macos`](examples/hello-macos) — a minimal
SwiftPM macOS app with one resource:

```sh
# Inspect the deterministic plan dump (works everywhere):
cargo run -p hbr-cli -- plan --repo examples/hello-macos --json

# Probe the toolchain (per-check ok|warn|fail with HBR codes):
cargo run -p hbr-cli -- doctor --repo examples/hello-macos
```

A real `hobereau build` compiles with `swiftc`/`clang`, links with `pgr`
or `ld64` and assembles `HelloApp.app` — that path needs macOS with
Xcode (or `DEVELOPER_DIR`) and, for the peregrine backend, the `pgr`
binary. On Linux the identical pipeline is proven end-to-end by the
fake-tool tests (`cargo test -p hbr-cli`), including the no-change
rebuild with zero tool invocations and the cross-root byte-identity
verify (R0).

## License

Dual-licensed under either of:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

at your option.
