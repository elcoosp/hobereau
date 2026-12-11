# ADR-0022 — S10 pgrd protocol contract: independent codec, hard gate, fallback ladder

Status: accepted (HM-59, research spike S10). Question (S10, ROADMAP
Part B): *how fast does peregrine's `PROTO_VERSION` move, and what does a
stable client contract need from peregrine?* This ADR names the decision
the milestone's scope line makes conditional on ("production code starts
only after the ADR names a decision").

## Method

Read peregrine's published surface (the `elcoosp/peregrine` repository):
the README's daemon section and the per-milestone wire-version
annotations, and the authoritative source
`crates/pgr-daemon/src/protocol.rs` (the single source of truth for
`PROTO_VERSION`, fetched 2026-12-11). Cross-checked against the
recorded-truth stamps already pinned in `hbr-link`
(`tests/real_pgr.rs`: commit `60f1138…`, `pgr (Peregrine) 0.22.0`,
binary sha256 `9a0c3e66…`) and ADR-0013 (the firewall: independent codec,
hard-gated on `PROTO_VERSION` and a pinned release tag, never patch
peregrine).

## Evidence

- `PROTO_VERSION: u32 = 83` as of "M10 rung 5, slice 2 (v83 wire)". The
  wire version is bumped **per milestone** — the README annotates v25
  (M36) through v83 (M10), with v40 served time report, v43 verify
  verdict, v44 check selection, v45 provenance, v46 link map, v47
  order-file rank table, v54/v59/v67/v72/v81/v82 warning tails, v83 the
  CPU-family byte. The churn is **confined to the `LinkConfig` body
  tail** (additive one-byte and count-prefixed fields appended in
  version order).
- The **outer skeleton is stable**: the frame shape
  (`u32 LE payload-length | payload`, payload = `u32 LE tag | body`, no
  serde, hand-packed little-endian), the nine message tags
  (`HELLO=1`, `HELLO_ACK=2`, `LINK=3`, `NEED=4`, `BLOB=5`, `IMAGE=6`,
  `ERROR=7`, `SHUTDOWN=8`, `BYE=9`), the handshake (client `HELLO{proto}`,
  daemon `HELLO_ACK{proto, version}`), the content fetch
  (`NEED{hashes}` → `BLOB{hash,len,bytes}`), the `IMAGE` reply (tiles or
  full image + a 32-byte image hash), and the hard version gate
  (`DecodeError::Proto { peer, ours }` → the client falls back, never
  guesses).
- `content_hash` is **SHA-256** (`sha2`), 32-byte hashes, lowercase hex.
- **No standalone protocol specification** lives under peregrine's
  `docs/` (only `COMPAT.md`, the performance roadmap, `BENCHMARKS.md`,
  `MIGRATION.md`); the wire is described only through scattered README
  milestone annotations and deferred to source as the single source of
  truth.

## Decision

**GO.** Hobereau ships an *independent* frame codec (no `pgr-*` crate
dependency, per ADR-0013) for peregrine's stable outer skeleton — the
framing, the nine tags, the handshake, the `NEED`/`BLOB` content fetch,
the `IMAGE` reply, `ERROR`/`SHUTDOWN`/`BYE`, and SHA-256 content hashes —
hard-gated on the pinned `PROTO_VERSION` (83) and the pinned release tag
(`0.22.0`) in `peregrine.lock`. The `LinkConfig` body is implemented as a
**contracted subset** (v1–v18: ident, filetype, entry symbol, platform,
minos, sdk, the v5 policy bytes, undefined policy, rpaths, source
version, install name, current/compatibility version, exported/unexported
patterns, dead-strip pair, load symbols, icf, and the v6–v61 dylib
record) covering the link surface `hbr-link`'s `LinkRequest` already
maps; the v19–v83 config tail (chain-word format, pagezero, init offsets,
segment protections, stack/image-base, umbrella, dyld envs, aliases,
bundle loader, dylinker, no-pie, section aligns, header pad,
data-in-code, function starts, uuid source, ObjC category merging, and
the M117–v83 CPU-family tail) is **deferred** — hobereau's link requests
do not currently exercise those advanced layout knobs.

The hard version gate is the safety net the churn demands: when a future
peregrine daemon bumps `PROTO_VERSION` past 83, or speaks a `LinkConfig`
tail the contracted codec does not cover, the client **refuses to speak**
and falls back to the one-shot `PeregrineLinker` (HM-27, the stable CLI)
then `Ld64Linker`, with the refusal as a journaled `Event::Fallback`
reason — exactly A1. Hobereau records the gap as a typed diagnostic
(`HBR-07xx`) and a PR-body drift note; **hobereau never patches
peregrine** (ADR-0013).

## Consequences

- The codec's outer skeleton and handshake are byte-compatible with
  peregrine's real wire (the framing, tags, handshake, `NEED`/`BLOB`,
  SHA-256 hashes are peregrine's, not a mirror) — so A1 (the version
  gate → fallback) is provable against a real pgrd handshake and against
  a `FakeDriver` announcing a mismatched proto.
- The warm-relink path (A2 byte-identity, A3 crash-safety) is provable
  under T2 via recorded frames (the milestone's named `FakeDriver` and
  goldens). The **T3 real-pgrd warm relink is hardware-gated** (macOS +
  pgrd installed) and **deferred** until the contracted `LinkConfig` is
  widened to the full v1–v83 tail a real link exercises; the conformance
  gate is the feature-gated `real-pgrd` integration test, not-run in this
  sandbox, wired to macOS CI.
- HM-59 lands `status: partial` (C.7) with the exact T3 pins open: A2-real
  (warm relink byte-identity over real pgrd), A3-real (crash-safety over
  real pgrd warm relink), and the full real-pgrd warm-relink wire path.
- Recorded frames under `fixtures/pgrd/` are the **contracted codec's
  canonical encoding**, stamped `pgr 0.22.0` / `wire v83`; they are NOT
  captured from a real pgrd (no pgrd in this sandbox). A real capture is
  the T3 follow-up; the stamps name the target the capture must match.
- New diagnostics `HBR-0729`–`HBR-0733` appended to the registry
  (codec/proto-mismatch/frame-malformed/tag-unknown, the warm-relink
  tile-hash mismatch, the partial-output refusal) — never renumbering or
  reusing the existing `HBR-0701`–`HBR-0728`.
