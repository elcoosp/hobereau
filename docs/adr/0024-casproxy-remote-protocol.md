# ADR-0024 — S1b: hbr-casproxy speaks the LLVM `RemoteCacheProto` gRPC (KeyValueDB + CASDBService) over a Unix socket, backed by hbr-cas (HM-62)

Status: accepted (HM-62 spike S1b — "study open implementations (Tuist, Bitrise)
and the LLVM CAS remote protocol; protocol fixtures recorded"). HM-62's spike
line (`milestones/HM-62.md`, Scope): "Spike S1b: study open implementations
(Tuist, Bitrise) and the LLVM CAS remote protocol; protocol fixtures recorded."
The spike protocol (ROADMAP C.6) requires this ADR to name the decision before
production code starts.

## Question

What wire protocol does `hbr-casproxy` (HM-62) speak to let teams that stay on
Xcode use hobereau's cache — a local service backing the Xcode 26 / swift
build compilation cache onto `hbr-cas` (HM-10), without modifying the Xcode
project (the HM-62 FENCE) and without faking a real-tool result (C.7) — and
what is the smallest honest decision the spike lands?

## Method and evidence

The sandbox has no macOS toolchain and no Xcode 26 build, so this spike is
**secondary research** over the public implementations ROADMAP Appendix B
names for "Compilation caching" / "Remote & hosts". Primary on-toolchain
confirmation (recording a real `xcodebuild` compilation-cache remote-service
exchange against the pinned toolchain) is the T3 follow-up this ADR explicitly
defers (C.7: complete everything provable under T2 first, record the rest).
The evidence chain — four independent sources converging on one protocol:

- **The protocol is gRPC, defined by LLVM's `RemoteCacheProto` under
  `swiftlang/llvm-project`.** The Bitrise engineering blog "Lifting the hood
  on Build Cache for Xcode"
  (`https://bitrise.io/blog/post/lifting-the-hood-on-build-cache-for-xcode`,
  2025-11-11) names the proto file
  `swiftlang/llvm-project` `llvm/lib/RemoteCachingService/RemoteCacheProto/compilation_caching_cas.proto`
  and describes two API layers: a **KV (action-cache) API** ("a cache key is
  generated and used to query the cache" — `GetValue called with key:` log
  lines, hex keys) and a **CAS API** ("the storage is accessed using the hash
  of the object as the key"), plus a `SetSession called with invocation ID`
  session operation. The Tuist blog "Speed up your builds with the remote
  Tuist cache for Xcode"
  (`https://tuist.dev/blog/2025/10/22/xcode-cache`, 2025-10-22) independently
  confirms gRPC and links the LLVM `RemoteCachingService` / `RemoteCacheProto`
  definitions.
- **The protocol has exactly two gRPC services** — confirmed by the
  open implementation `Timing-GmbH/CASBuildCache`
  (`https://github.com/Timing-GmbH/CASBuildCache`, "a high-performance LLVM
  Content-Addressable Storage cache server compatible with Xcode 26's
  compilation cache system"). Its `Protocol` section names:
  - `KeyValueDB` (the action cache): `GetValue` ("look up cached outputs by
    action fingerprint"), `PutValue` ("store outputs for an action").
  - `CASDBService` (the content-addressed storage): `Get`/`Put` ("store and
    retrieve CAS objects (blob + references)"), `Load`/`Save` ("store and
    retrieve CAS blobs (no references)").
  - Two proto files: `proto/compilation_caching_kv.proto` (the KeyValueDB
    service) and `proto/compilation_caching_cas.proto` (the CASDBService).
  These are **NOT** the Bazel REAPI methods (no `GetActionResult` /
  `FindMissingBlobs`); they are LLVM/Xcode 26's own compilation-caching
  protocol.
- **The deployment shape is a local Unix-socket gRPC proxy.** Both Tuist and
  Bitrise run a **local proxy** that implements the LLVM gRPC server
  interface and exposes a Unix domain socket; Xcode connects to the socket.
  Tuist: "Tuist runs a gRPC socket proxy as a local daemon that bridges the
  build system's remote cache requests to Tuist's edge infrastructure …
  listens on a Unix domain socket." Bitrise: "Bitrise runs a local proxy
  that … implements the LLVM gRPC server interface locally … exposes a Unix
  domain socket that Xcode connects to" (e.g.
  `unix:///var/folders/.../T/xcelerate-proxy.sock`). The build system points
  at the socket via the `COMPILATION_CACHE_REMOTE_SERVICE_PATH` build setting.
- **The build settings that route Xcode at the proxy** (Bitrise's CLI
  wrapper injects these into every `xcodebuild` invocation):
  `COMPILATION_CACHE_ENABLE_PLUGIN=YES`,
  `SWIFT_ENABLE_COMPILE_CACHE=YES`, `CLANG_ENABLE_COMPILE_CACHE=YES`,
  `SWIFT_ENABLE_EXPLICIT_MODULES=YES`, `COMPILATION_CACHE_REMOTE_SERVICE_PATH=<socket>`,
  plus `COMPILATION_CACHE_ENABLE_INTEGRATED_QUERIES` /
  `COMPILATION_CACHE_ENABLE_DETACHED_KEY_QUERIES`. Tuist's `tuist setup cache`
  sets `COMPILATION_CACHE_ENABLE_CACHING=YES`,
  `COMPILATION_CACHE_ENABLE_PLUGIN=YES`,
  `COMPILATION_CACHE_REMOTE_SERVICE_PATH=$HOME/.local/state/tuist/<org>_<project>.sock`.
  This is exactly the `hobereau xcode-env` command HM-62 names — it prints
  the build settings pointing xcodebuild at the proxy socket (the FENCE: no
  Xcode project modification, only build settings).
- **Cross-root sharing is inherent to content-addressing.** The Tuist blog:
  "the same artifact compiled on a CI runner can be reused on a developer's
  laptop at a different path … there's no need to sync entire derived data
  directories — individual artifacts are fetched on demand." The
  CASBuildCache server hashes content with **BLAKE3 + domain separation**
  (`cas-build-cache:blob:v1:` / `cas-build-cache:object:v1:`), so identical
  inputs produce identical hashes regardless of root. This rides hobereau's
  R0 prefix-mapping (`-file-prefix-map`/`-debug-prefix-map`, ADR-0019) — the
  same decision ADR-0023 §"Path-prefix portability" confirmed for the
  compiler CAS; HM-62 inherits it (A3 cross-root sharing).
- **The SE-0547 thread**
  (`https://forums.swift.org/t/se-0547-swiftpm-support-for-compilation-caching/89191`)
  poses the design question directly: "Can we ship an LLVM plugin on all
  platforms and expect developers to only provide an implementation of the
  gRPC remote caching protocol instead?" — confirming the gRPC remote
  caching protocol is the integration point a third-party cache (hobereau)
  implements.

## Decision

**Go** — proceed with the HM-62 design, sliced vertically. The spike lands
the ADR (this document) plus recorded protocol fixtures under
`fixtures/casproxy/` (representative `KeyValueDB` / `CASDBService`
request/response frames, secondary-source, honest "not a primary recording"
note per C.7). Production code starts only after this ADR names the decision
(C.6); this spike ships no production code.

1. **`hbr-casproxy` speaks the LLVM `RemoteCacheProto` gRPC — the two
   services the open implementations and the proto files name.** The
   `KeyValueDB` service (`GetValue`/`PutValue`) is the action cache; the
   `CASDBService` (`Get`/`Put`/`Load`/`Save`) is the content-addressed blob
   store. HM-62 A1: "The proxy answers the recorded request/response frames
   from the protocol fixtures (T2) and rejects unknown protocol versions
   with a typed diagnostic." These are NOT the Bazel REAPI methods; a
   future remote tier (HM-97) may bridge REAPI, but the proxy's native
   protocol is LLVM's own.
2. **The backing store is `hbr-cas` (HM-10), split across its two existing
   halves.** `KeyValueDB` → `hbr_cas::ActionCache` (the `ActionKey` →
   `OutputManifest` map, `cache.rs:223 pub struct ActionCache`, `:262 put`,
   `:281 get`); `CASDBService` → `hbr_cas::CasStore` (the content-addressed
   blob store, `store.rs:86 pub struct CasStore`, `:305 put_content`,
   `:326 get_content`). HM-62 A4: "Proxy storage is the hbr-cas store; GC
   and quota apply" — the `CasStore` mark-sweep GC and the action-cache
   quota HM-10 already ships.
3. **The proxy is a local Unix-socket gRPC server, the shape Tuist and
   Bitrise both use.** Xcode connects to the socket
   (`COMPILATION_CACHE_REMOTE_SERVICE_PATH`); the proxy fronts `hbr-cas`
   and (optionally) a remote tier (HM-97). HM-62 A2: "With xcodebuild
   configured for the proxy (T3), a second clean build reports
   compile-cache hits served by the proxy."
4. **`hobereau xcode-env` prints the build settings that route xcodebuild
   at the proxy socket** — the FENCE holds (no Xcode project modification):
   `COMPILATION_CACHE_ENABLE_CACHING`/`COMPILATION_CACHE_ENABLE_PLUGIN`/
   `COMPILATION_CACHE_REMOTE_SERVICE_PATH` (+ `SWIFT_ENABLE_COMPILE_CACHE` /
   `CLANG_ENABLE_COMPILE_CACHE` / `SWIFT_ENABLE_EXPLICIT_MODULES`). This is
   the Bitrise CLI-wrapper / Tuist `setup cache` posture, minus the
   `xcodebuild`-hijack (hobereau prints the settings; the user wires them).
5. **Cross-root sharing (A3) rides R0 prefix-mapping** (ADR-0019 /
   ADR-0023 §"Path-prefix portability") — content-addressing + prefix-map
   makes artifacts portable across checkout roots; no root-relative
   addressing. HM-62 A3: "Entries written by one checkout root are served
   to another as far as the compiler's keys allow, measured and documented."
6. **The action cache stays authoritative** (HM-61 FENCE, inherited). The
   proxy is a sidecar cache service; hobereau's `ActionKey`/`ActionCache`
   remains the constructive-trace root. A compile-cache hit served by the
   proxy short-circuits the frontend invocation, not the action — the same
   FENCE HM-61 A2's `compile_cache_lookup` honors.

## Consequences

- HM-62's T2-provable scope is the protocol seam: a sans-IO gRPC
  request/response decoder for the `KeyValueDB` + `CASDBService` frames
  (the recorded fixtures under `fixtures/casproxy/` are its T2 evidence),
  backed by the real `hbr-cas` store. The real gRPC server + the real
  Xcode exchange are the T3 macOS-only parts (the `corpus`-feature-gated,
  `#[ignore]`d tests that ride `.github/workflows/macos.yml`).
- The protocol is **not** Bazel REAPI; a future remote-execution tier
  (HM-97) that needs REAPI interoperability will require a bridge, not a
  reuse of the proxy's service definitions. Recorded as a follow-up.
- The `hobereau xcode-env` command is additive to the CLI surface
  (append-only, C.8); it prints build settings only, never modifying the
  Xcode project (FENCE).
- The proxy introduces a new diagnostic block `HBR-20xx` (HM-62 front
  matter allocates it) for protocol-version rejection, malformed frames,
  and store failures — to be appended when the production code lands.
- Drift (reported, not edited per C.8): the `milestones/HM-62.md` file
  carries a copy-pasted "Research spike S1" section identical to HM-61's
  (about LLVM CAS compile caching) — the real HM-62 spike is the "S1b"
  this ADR records; the stray section is template drift for a human to
  reconcile via a docs milestone.
