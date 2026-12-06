# hobereau

A Rust-native build orchestrator for Apple platforms: hobereau replaces
`xcodebuild`/XCBuild with a hermetic, content-addressed action graph, drives
Apple's open-source compilers (`swiftc`, `clang`) directly, and links through
[peregrine](https://github.com/elcoosp/peregrine) — a deterministic,
verifier-first Mach-O linker — with Apple `ld64` as an explicit, journaled
fallback.

Status: pre-1.0, targeting v0.1. The plan of record — milestones HM-01…HM-20,
workspace layout, contracts and gates — lives in
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Development

The workspace is a Cargo monorepo (`crates/hbr-*`), pinned to Rust 1.99.1 via
`rust-toolchain.toml`. The full test suite runs on Linux without Xcode
(fake-tool integration tests; real-toolchain corpus tests are opt-in and
never required).

```sh
cargo build --workspace
cargo test --workspace --all-features
cargo test --workspace --benches
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings -W clippy::pedantic
```

Examples are runnable demos of each milestone's capability:

```sh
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
```

## License

Dual-licensed under either of:

- [LICENSE-MIT](LICENSE-MIT)
- [LICENSE-APACHE](LICENSE-APACHE)

at your option.
