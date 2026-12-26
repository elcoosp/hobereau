# Primary recording — xcodebuild 26.4 ↔ hbr-casproxy (HM-62 A2, T3)

This is the **primary** on-toolchain recording the S1b spike deferred
(ADR-0024 §"Method and evidence"; ROADMAP C.7: recorded fixtures carry
tool version stamps). It was captured by the T3 test
`crates/hbr-casproxy/tests/hm62_t3.rs::t3::a2_real_xcodebuild_second_clean_build_reports_hits_served_by_the_proxy`
(this slice, slice e) on a real macOS host.

- Toolchain stamp: macOS 26.6.2 (25G83), Xcode 26.4 (17E192),
  Apple Swift version 6.3 (swiftlang-6.3.0.123.5 clang-2100.0.123.102),
  `swiftlang/llvm-project` branch `next` proto files
  `llvm/lib/RemoteCachingService/RemoteCacheProto/compilation_caching_kv.proto`
  and `compilation_caching_cas.proto` (the wire schema the daemon mirrors
  matches field-for-field).
- Subject: a minimal SwiftPM package (`Probe`, one executable target)
  built twice with the exact `COMPILATION_CACHE_*` build settings
  `hobereau xcode-env` prints, against `hobereau cas serve --socket`
  (the real `LlvmCacheServer` over the real `hbr-cas` store).
- Outcome: first clean build `CompilationCacheMetrics: note: 0 hits / 4
  cacheable tasks (0%)`; DerivedData wiped; second clean build
  `note: 4 hits / 4 cacheable tasks (100%)`, no `CAS error` warnings.

## The wire shapes the real client sends (recorded, not assumed)

The representative fixture (`protocol-frames.yaml`) was written before
the toolchain recording and differs from the real client in three
places; the daemon glue translates between them (the T2 handler contract
stays unchanged):

1. **Opaque 65-byte ids and keys.** `KeyValueDB` keys and `CASDataID.id`
   are 65 bytes: a leading `0x00` byte followed by 64 raw bytes, not an
   ASCII digest string. The daemon's `Save`/`Put` responses assign
   `0x00 ++ 64 lowercase hex` ids and the client echoes them back.
2. **Opaque `Value` maps.** `PutValue.value.entries` is an arbitrary
   keyed byte map (`{"value": <binary>}`, 218–875 bytes here), not the
   single empty-keyed digest string the T2 fixtures carry. The daemon
   stores it opaquely (deterministic key-sorted encoding in a `CasStore`
   content blob, the `ActionCache` manifest pointing at it).
3. **`CASBytes.file_path` on `Save`.** The client saves its leaf link
   files (`temp-…-v8.*.leaf.lnk`) by path; the daemon reads the file
   synchronously. (`Data` blobs are 149–37 520 bytes in the same build.)

## The recorded request sequence (first clean build)

- `GetValue` × 4 — `KEY_NOT_FOUND` (cold cache).
- `CASDBService.Save` — `Data` (37 520 bytes) → assigned id.
- `KeyValueDB.PutValue` — the opaque `Value` map for one action key.
- `CASDBService.Save` — `FilePath` leaf link, then `Data` blobs.
- `PutValue` × 3 — the remaining action values.
- Second clean build: `GetValue` hits + `Load`/`Get` served from the store;
  xcodebuild reports `4 hits / 4 cacheable tasks (100%)`.
