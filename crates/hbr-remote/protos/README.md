# Vendored REAPI protobuf definitions (HM-97 slice b)

The `.proto` files under this directory are verbatim vendored copies — the
source of record for the REAPI wire vocabulary `hbr-remote` speaks. The
generated Rust message code committed under `src/reapi/` is produced from
them by the recipe below. Nothing in this directory is compiled by
`protoc` at build time: CI builds the committed code only.

## Provenance

| File | Source | Commit / version |
|---|---|---|
| `build/bazel/remote/execution/v2/remote_execution.proto` | github.com/bazelbuild/remote-apis | `78a9395b6530ba67127ad349a904b0a992c258f3` (master, fetched 2026-12-15) |
| `build/bazel/semver/semver.proto` | github.com/bazelbuild/remote-apis | same commit |
| `google/bytestream/bytestream.proto` | github.com/googleapis/googleapis | master, fetched 2026-12-15 |
| `google/longrunning/operations.proto` | github.com/googleapis/googleapis | master, fetched 2026-12-15 |
| `google/api/{annotations,http,client,field_behavior,launch_stage}.proto` | github.com/googleapis/googleapis | master, fetched 2026-12-15 |
| `google/rpc/status.proto` | github.com/googleapis/googleapis | master, fetched 2026-12-15 |
| `google/protobuf/{any,descriptor,duration,empty,timestamp,wrappers}.proto` | github.com/protocolbuffers/protobuf | v29.3 (`src/google/protobuf/`) |

Everything is Apache-2.0 (in `deny.toml`'s approved set). The whole
closure compiles clean with `protoc 29.3`:
`protoc --proto_path . --descriptor_set_out /dev/null build/bazel/remote/execution/v2/remote_execution.proto google/bytestream/bytestream.proto`.

## Why committed generated code

The alternative — `tonic-build` in a `build.rs` — needs `protoc` on every
build machine (prost-build shells out to it), and this repo's gates pin
`-D warnings` with pedantic clippy enabled, which generated glue cannot
pass (its `Result` methods carry no `# Errors` sections; its routing
match overruns the function-length heuristic; the workspace forbids allow
attributes everywhere, §6). The committed form keeps the gate surface
byte-stable and protoc-free, and the hand-written client
(`src/grpc.rs`) and reference server (`src/mock_reapi.rs`) hold the
pedantic bar by construction.

## Regeneration recipe (one-off, not part of CI)

1. Fetch the sources in the table above (exact commits pinned).
2. `cargo new /tmp/gen-reapi` with
   `tonic-prost-build = "0.14.10"` and `prost-build = "0.14.6"`; run
   `tonic_prost_build::configure().build_client(false).build_server(false).disable_comments(["."]).out_dir(out).compile_protos(&[...roots...], &[protos])`
   with roots `build/bazel/remote/execution/v2/remote_execution.proto`
   and `google/bytestream/bytestream.proto`, `PROTOC` pointing at a
   protoc 29.x binary.
3. Post-process each generated file
   (`scripts/reapi-postgen.sh <gen-out> <crate>/src/reapi`):
   - strip the builder's default allow-type attributes (`§6` forbids
     allow attributes anywhere),
   - strip the proto doc comments (prost-build's `disable_comments`
     covers field comments only, and the message-level ones fire the
     pedantic `doc_markdown` gate; the documentation of record is THESE
     proto sources),
   - mark the generated per-enum name helpers (`as_str_name`,
     `from_str_name`) `#[must_use]` (the pedantic `must_use_candidate`
     gate).
4. Keep the module nesting exactly as `src/reapi/mod.rs` declares it —
   the generated cross-package references climb `super` chains to the
   crate root, so the layout is part of the generated contract.
5. `cargo fmt` the result once; the committed form is fmt-canonical.

The gRPC client and server glue is NOT generated: it is hand-written
(`src/grpc.rs`, `src/mock_reapi.rs`) against tonic's public API, following
the generated shape. Regenerate messages only.
