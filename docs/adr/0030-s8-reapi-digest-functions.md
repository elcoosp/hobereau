# ADR-0030 — S8 REAPI digest functions: negotiate BLAKE3, lazily map to SHA-256

Status: accepted (HM-97 spike S8; slice a of the XL row — the negotiation
module, the persisted mapping and the first real backend lane land with it).

## Question

Which digest functions do the REAPI-family cache servers in the wild
actually advertise, how does hobereau's client negotiate between BLAKE3 and
SHA-256 per ADR-0010 (D10), and what is the honest cost of the fallback when
the negotiated function is not the local CAS's BLAKE3?

## Method

Read the protocol of record
(`bazelbuild/remote-apis` `remote_execution.proto`, the `DigestFunction.Value`
enum and the `ServerCapabilities`/`CacheCapabilities` `digest_functions`
fields) and the public record of four servers named by the spike (bazel-remote,
Buildbarn, BuildBuddy, NativeLink): the bazel-remote BLAKE3 request thread,
the NativeLink architecture page, the Meroton/Buildbarn deployment blog and
BuildBuddy's Bazel 7 post. No REAPI server was run in the analysis sandbox;
every fact below carries its source, and the recorded capability table
(`fixtures/remote/digest-capabilities.json`) is consumed by a T1 test that
pins the negotiation decision per server row.

## Evidence

| Fact | Source |
|---|---|
| REAPI `DigestFunction.Value` is a closed enum: `UNKNOWN=0, SHA256=1, SHA1=2, MD5=3, VSO=4, SHA384=5, SHA512=6, MURMUR3=7, SHA256TREE=8, BLAKE3=9` | `build/bazel/remote/execution/v2/remote_execution.proto` (bazelbuild/remote-apis `main`, lines 2237-2324), fetched 2026-12-15 |
| `ServerCapabilities.digest_functions` (repeated, field 1) and `CacheCapabilities.digest_functions` (repeated, field 5) carry the advertised set; implementations "should consider the repeated digest_functions field first, falling back to this singular field if digest_functions is unset" | same proto, lines 2431, 2585-2586, 2610 |
| bazel-remote is SHA-256-only today: its BLAKE3 request (2023-10-27) is still open with no PR; the code "assumes sha256 is the only hashing algorithm for bazel" (`emptySha256` in `server/grpc.go`, noted 2023-11-29); no maintainer verdict since | https://github.com/buchgr/bazel-remote/issues/710 (checked 2026-12-15) |
| NativeLink: "The digest function is SHA-256 or BLAKE3, negotiated per request rather than fixed at build time. Blobs stored under different digest functions do not share a namespace"; its changelog names `blobs/blake3/{hash}/{size}` subjects | https://docs.nativelink.com/explanations/architecture and https://docs.nativelink.com/reference/changelog (checked 2026-12-15) |
| Buildbarn extended its supported digest algorithms with `blake3` (Meroton deployment blog, dated 2025-12-31) and discusses BLAKE3 chunked hashing in its CAS decomposition ADR — recent, so not every deployment advertises it | https://meroton.github.io/blog/tags/buildbarn and https://github.com/buildbarn/bb-adrs/blob/main/0003-cas-decomposition.md (checked 2026-12-15) |
| BuildBuddy: no public server-side BLAKE3 confirmation found; its Bazel 7 post states the constraint from the client side ("If you use a remote cache, it needs to also support BLAKE3 digests"), and its own `shared.bazelrc` enables BLAKE3 for its internal builds — the server capability stays recorded as SHA-256 here | https://www.buildbuddy.io/blog/how-bazel-7-0-makes-your-builds-faster and https://github.com/buildbuddy-io/buildbuddy/blob/master/shared.bazelrc (checked 2026-12-15) |
| Bazel ≥ 7 clients can be told `--digest_function=blake3`; bazel 8 discussed making BLAKE3 the default hash function (proposal discussion, not a shipped default in the sources read) | https://stackoverflow.com/questions/79432504 and https://github.com/bazelbuild/bazel/discussions/22011 (checked 2026-12-15) |

## Decision

1. **Negotiate from the advertised set, prefer BLAKE3.** The client calls
   Capabilities (or, for the HTTP lane, takes the backend's configured digest
   function) and selects from `digest_functions`: `BLAKE3` when advertised,
   else `SHA256`, else an empty-negotiation refusal (`HBR-1905`). BLAKE3 is
   preferred because it is the local CAS's digest (`hbr_fs::Digest`,
   `Digest::of_bytes`): a BLAKE3-negotiated session needs no re-hash on either
   side — the remote key IS the local key.
2. **SHA-256 is computed lazily, only for remote-bound blobs.** When the
   negotiated function is SHA-256, the client hashes a blob the moment it
   crosses the wire (upload push or verified fetch) — never eagerly for the
   whole CAS. A fetched blob is verified twice: against the advertised SHA-256
   key the server named, and against the caller's BLAKE3 identity once
   materialized (`hbr_cas::CasStore::put_content` re-derives the BLAKE3 name
   from the bytes, so a poisoned pair can never enter the local CAS under the
   wrong name).
3. **The BLAKE3↔SHA-256 mapping is persisted.** `<cache-root>/remote/
   digest-map.json` records `blake3_hex ↔ sha256_hex + size` for every
   remote-bound blob. The next push or fetch consults the map before hashing;
   the cost is paid once per blob. The map is advisory: a SHA-256-keyed fetch
   of a blob with no recorded mapping is an honest miss, never a full-CAS
   re-hash.
4. **The two lanes share one backend seam.** `hbr_remote::BlobBackend`
   exposes `digest_function()` plus `fetch/contains/put` on hex+size keys.
   The gRPC (tonic REAPI) lane and the http(s) (bazel-remote REST) lane both
   implement it; the cache facade is written against the seam. The negotiation
   of the gRPC lane rides the proto's `digest_functions` fields; the HTTP
   lane's function is the backend's configuration (bazel-remote has no
   Capabilities endpoint — it is SHA-256 per the recorded evidence).

## Consequences

- The facade must hold both digests on the SHA-256 path and journal the
  remote tier honestly (HM-97 A2: `Event::CacheHit` with
  `CacheTier::Remote` — the event schema's doc comment already names the
  "remote" tier as the hbr-remote arrival, HM-11).
- A digest mismatch quarantines (`HBR-1902`) without failing the build
  (HM-97 A1): the offending bytes are written under the CAS root's
  `quarantine/` convention (`hbr_cas` HM-10 A4) with the refused key in the
  name, never materialized.
- The empty-negotiation and unreachable-backend refusals are typed
  (`HBR-1905`, `HBR-1901`) and the outage degrades to local-only with one
  journaled warning (HM-97 A3, fault injection).
- The capability table is a recorded fixture consumed by tests; re-checking a
  server's advertised set updates the fixture and its `checked` date, and the
  test pins the decision per row (A4's negotiation half; the Capabilities-RPC
  half lands with the gRPC lane).
