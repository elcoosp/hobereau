# Provenance — fixtures/casproxy

`protocol-frames.yaml` is a **representative** recording of the LLVM
compilation-cache remote protocol's request/response frames, NOT a primary
recording. The sandbox has no macOS toolchain and no Xcode 26 build, so
hobereau cannot record a real `xcodebuild` ↔ compilation-cache-remote-service
gRPC exchange here (ROADMAP C.7: "Never fake a real-tool result; recorded
fixtures must carry tool version stamps"). This fixture stands in for the
frame shapes the T2 protocol-decoding suite exercises on Linux; the real
recording is the deferred T3 primary (ADR-0024).

- Constructed: 2026-12-12 (HM-62 spike S1b) to mirror the two gRPC services
  the open implementations and the LLVM proto files name (ADR-0024 §"Method
  and evidence"):
  - `KeyValueDB` (the action cache): `GetValue` / `PutValue`, keyed by the
    action fingerprint (a hex digest).
  - `CASDBService` (the content-addressed storage): `Get` / `Put` (blob +
    references) and `Load` / `Save` (blobs, no references), keyed by the
    BLAKE3 content digest (domain-separated, the
    `cas-build-cache:blob:v1:` / `cas-build-cache:object:v1:` prefix the
    CASBuildCache server documents).
  - A `SetSession` frame carrying the invocation id (the Bitrise blog's
    `SetSession called with invocation ID` log line).
- Secondary sources (ROADMAP Appendix B, "Compilation caching" / "Remote &
  hosts"):
  - `https://bitrise.io/blog/post/lifting-the-hood-on-build-cache-for-xcode`
    (2025-11-11 — names the proto file
    `swiftlang/llvm-project`/`llvm/lib/RemoteCachingService/RemoteCacheProto/compilation_caching_cas.proto`;
    describes the KV + CAS + session layers; the local Unix-socket proxy;
    the `COMPILATION_CACHE_*` build settings).
  - `https://tuist.dev/blog/2025/10/22/xcode-cache` (2025-10-22 — confirms
    gRPC; the local gRPC socket proxy daemon; the `COMPILATION_CACHE_*`
    build settings; content-addressed cross-root sharing).
  - `https://github.com/Timing-GmbH/CASBuildCache` (the open LLVM CAS cache
    server — names the `KeyValueDB` `GetValue`/`PutValue` and
    `CASDBService` `Get`/`Put`/`Load`/`Save` RPCs; the
    `proto/compilation_caching_kv.proto` /
    `proto/compilation_caching_cas.proto` files; the BLAKE3 domain-separated
    blob/object hashing).
  - `https://forums.swift.org/t/se-0547-swiftpm-support-for-compilation-caching/89191`
    (SE-0547 — "an implementation of the gRPC remote caching protocol").
- Tool version stamp: **none — this is a representative sample, not a
  recording from a pinned toolchain.** The real tool version stamp (the
  Xcode 26 / swift-frontend version, the exact proto schema version) lands
  with the T3 macOS corpus recording (the `corpus`-feature-gated,
  `#[ignore]`d test that rides `.github/workflows/macos.yml`).
- The digests/keys are 64-char hex placeholders (BLAKE3-sized), NOT real
  content digests — the frame SHAPE is the fixture, not the bytes. The
  `version` field carries the protocol version the proxy rejects when
  unknown (HM-62 A1: "rejects unknown protocol versions with a typed
  diagnostic").
- The blob/object digests carry the `cas-build-cache:blob:v1:` /
  `cas-build-cache:object:v1:` domain-separation prefix the CASBuildCache
  server documents, so a T2 decoder exercises the prefix the real server
  keys on.
