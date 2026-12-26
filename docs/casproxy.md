# The Xcode compile-cache proxy (HM-62)

`hbr-casproxy` lets teams that stay on Xcode use hobereau's cache: a
local service speaking the LLVM compilation-cache remote service
protocol, backed by the `hbr-cas` store. This entry is the user-facing
summary; the architecture stays in `docs/ARCHITECTURE.md` and the plan
in `milestones/HM-62.md` (ADR-0024 records the protocol decision).

## The flow

1. Start the daemon over a Unix socket:

   ```text
   hobereau cas serve --socket ~/.cache/hobereau/casproxy.sock
   ```

   It prints the one-line `casproxy-serve-v1` startup document and
   serves `compilation_cache_service.keyvalue.v1.KeyValueDB` and
   `compilation_cache_service.cas.v1.CASDBService` until terminated.

2. Point `xcodebuild` at the socket with the build settings
   `hobereau xcode-env` prints (`COMPILATION_CACHE_ENABLE_CACHING`,
   `COMPILATION_CACHE_ENABLE_PLUGIN`,
   `COMPILATION_CACHE_REMOTE_SERVICE_PATH`, `SWIFT_ENABLE_COMPILE_CACHE`,
   `CLANG_ENABLE_COMPILE_CACHE`, `SWIFT_ENABLE_EXPLICIT_MODULES`). No
   Xcode project is modified (the HM-62 FENCE).

3. The first clean build uploads through the proxy; a second clean build
   reports `CompilationCacheMetrics: N hits / M cacheable tasks` served
   by the proxy.

## Storage, GC and quota

The backing store is the real `hbr-cas` store (A4): `hbr-cas` GC and the
proxy's byte-budget quota (`--quota` / `Quota`) apply to the proxy's
content directly. `hobereau cas gc` runs the mark-sweep and prints the
`casproxy-gc-v1` report; `hobereau cas proxy` prints the store status.

## Provenance

The wire shapes the real client sends were recorded on Xcode 26.4
(`fixtures/casproxy/XCODE-26.4-RECORDING.md`): opaque 65-byte ids and
keys, opaque keyed `Value` maps, and `CASBytes.file_path` on `Save`. The
daemon translates between that wire contract and the sans-IO handler
contract the T2 fixtures encode.
