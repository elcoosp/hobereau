# peregrine resident daemon (`pgrd`) wire contract

> The stable client contract `hbr-link`'s independent `pgrd` codec speaks
> (HM-59, ADR-0022). This is **hobereau's contracted subset** of peregrine's
> wire — the outer skeleton and handshake are peregrine's own (byte-
> compatible); the `LinkConfig` body is the contracted v1–v18 surface
> hobereau's `LinkRequest` maps. The full v1–v83 tail and real-pgrd
> conformance are T3 (deferred, feature-gated). hobereau never patches
> peregrine (ADR-0013).

## Source of truth

- `PROTO_VERSION: u32 = 83` — peregrine `crates/pgr-daemon/src/protocol.rs`
  ("M10 rung 5, slice 2, v83 wire"). The single source of truth; hobereau
  pins it in `peregrine.lock` (`proto_version = 83`).
- Recorded-truth stamps (already pinned by HM-27's `real_pgr.rs`): peregrine
  commit `60f1138bced2a1e8a5e8719f1513ced013d85cc5`, banner
  `pgr (Peregrine) 0.22.0`, binary sha256
  `9a0c3e66d947a99a0b5357c946be65c014dd94f0812821b40fb0f3f5e61baf06`.

## Frame

Every message is `u32 LE payload-length | payload`, payload =
`u32 LE tag | body`. No `serde`; all multi-byte scalars are little-endian,
hand-packed. Lists are `u32 LE count` then that many entries; strings are
`u32 LE length` then UTF-8 bytes (decode is lossy); optionals are a
leading `u8` present byte (0/1) unless noted. Trailing bytes after a body
refuse (the `Reader::done` discipline).

## Tags

| const | value | dir | body |
|---|---|---|---|
| `HELLO` | 1 | C→S | `u32 proto` (the client's `PROTO_VERSION`) |
| `HELLO_ACK` | 2 | S→C | `u32 proto, str version` |
| `LINK` | 3 | C→S | the `LinkRequest` body (below) |
| `NEED` | 4 | S→C | `u32 n, n × [u8;32]` content hashes |
| `BLOB` | 5 | C→S | `[u8;32] hash, u64 len, bytes` |
| `IMAGE` | 6 | S→C | the image reply (below) |
| `ERROR` | 7 | S→C | `str message` |
| `SHUTDOWN` | 8 | C→S | empty |
| `BYE` | 9 | S→C | empty |

## Handshake and version gate (A1)

1. Client sends `HELLO { proto = 83 }`.
2. Daemon replies `HELLO_ACK { proto, version }`.
3. If `proto != 83` the client **refuses to speak** (`HBR-0729`
   `pgrd_proto_mismatch`), journals an `Event::Fallback { backend:
   peregrine, reason }` and falls back to the one-shot `PeregrineLinker`
   (HM-27), then `Ld64Linker` — exactly acceptance pin A1. The client
   never guesses a foreign proto.

## `LinkRequest` body (contracted v1–v18 + tail)

Written in this exact order (peregrine's `LinkRequest::encode`):

1. `u32 PROTO_VERSION` (83)
2. `encode_config` — the contracted `LinkConfig` (v1–v18, below)
3. `u32 force_load.len()` then per entry `bytes`
4. `u32 inputs.len()` then per entry `str name`, `[u8;32] hash`
5. `u32 archives.len()` then per entry `str name`, `u8 all_load`, `[u8;32] hash`
6. `record`: present byte; if 1, `bytes`
7. `u8 record_resolution`
8. `prev_output`: present byte; if 1, `[u8;32]`
9. `u8 audit`
10. `u8 tiles`
11. `u8 time`
12. `u8 trace`
13. `u8 verify`
14. `verify_checks`: present byte; if 1, `str`
15. `u32 why_export.len()` then per name `str`
16. `u8 why_load`
17. `u8 map`
18. `u32 why_live.len()` then per name `str`

### Contracted `LinkConfig` (v1–v18)

`ident: str`; `filetype: u8` (0 Execute, 1 Dylib, 2 Bundle, 3 Relocatable);
`entry_symbol: str`; `platform: u32`, `minos: u32`, `sdk: u32`; `u8
dynamic_linker`, `u8 fixup_chains`, `u8 adhoc`, `u8 flat_namespace`; `u8
undefined_policy` (0 Error, 1 DynamicLookup, 2 Warning, 3 Suppress); `u32
rpaths.len()` then `str` each; `source_version`: present byte, if 1 `u64`;
`install_name`: `opt_str`; `u32 current_version`, `u32 compatibility_version`;
`exported_only`: present byte, if 1 count + pattern each (pattern = `u8
kind` (0 Exact, 1 Glob) + `bytes`); `u32 unexported.len()` then pattern
each; `u8 dead_strippable`, `u8 dead_strip`; `u32 load_symbols.len()` then
`bytes` each; `u8 icf` (0 None, 1 Safe, 2 All); `u32 dylibs.len()` then per
dylib `str install_name`, `u32 current_version`, `u32 compatibility_version`,
`u32 exports.len()` + `bytes` each, `u8 weak`, `u8 reexport`, `u8 lazy`
(v7), `u8 upward` (v32), `u8 needed` (v57), `u8 hidden` (v61).

> The v19–v83 config tail (chain-word format, pagezero, init offsets,
> segment protections, stack/image-base, umbrella, sub-clients, dyld envs,
> aliases, bundle loader, dylinker, no-pie, section aligns, header pad,
> data-in-code, function starts, uuid source, ObjC category merging, and
> the M117–v83 CPU-family tail) is **deferred** — not part of hobereau's
> contracted surface. A real link that exercises a deferred field fails the
> version/content gate and falls back (A1); the gap is recorded as drift.

## `IMAGE` body (contracted)

`u64 entryoff`, `u64 fixup_slots`, `u32 hits`, `u32 misses`; then the
`u32 patch_count` (0 in the contracted subset), `u32 record_count`, `u32
audit_count` lists (empty unless the request set `record`/`audit`); then
the tiles branch selected by the request's `tiles` flag:
- `tiles = true` (the warm relink): `u64 final_size`, `u32 tile_count`,
  per tile `u64 offset` + `bytes`, then `[u8;32] image_hash`.
- `tiles = false` (the cold full image): `u64 len`, image `bytes`.

The client hash-verifies the warm-relink `image_hash` against
`content_hash` of the reassembled image (A2) and writes through atomic
rename (A3).

## Content hashes

`content_hash(bytes) -> [u8;32]` is **SHA-256** (`sha2`), `hex(hash)` is
lowercase hex. The `NEED`/`BLOB` exchange carries content by these hashes;
the client never sends a blob whose hash the daemon did not request.

## Crash and partial-output safety (A3)

The client writes the image to a **temp path beside the output** and
`fs::rename`s it into place only after the `image_hash` verifies. A daemon
crash mid-relink (the transport returns `Eof`/`Io` after `LINK`, or the
`IMAGE` never arrives) leaves the temp orphaned and the **previous output
intact** — never a partial file at the output path. The orphaned temp is
best-effort removed.

## Fallback ladder

`pgrd` (resident) → one-shot `PeregrineLinker` (HM-27 CLI) → `Ld64Linker`.
Every refusal is a journaled `Event::Fallback { backend, reason }` with a
typed `HBR-07xx` diagnostic; `backend = peregrine` fails closed, `auto`
falls back. hobereau records upstream gaps and never patches peregrine.


## Slice d (HM-59, 2026-12-13): the full v1–v83 config and the real reply shape

The contracted `LinkConfig` is the FULL v1–v83 body (every field peregrine's
`encode_config` writes, in its exact append order — the ADR-0022 v1–v18
subset deferral is closed): the typed tail alphabets
(`PgrdChainWordFormat`/`PgrdUuidSource`/`PgrdModulePolicy`/
`PgrdWeakReferenceMismatches`/`PgrdCommonsPolicy`/
`PgrdMultiplyDefinedPolicy`/`PgrdReadOnlyRelocs`/`PgrdCpuFamily`) refuse
unknown bytes. The IMAGE reply is the REAL server shape: the
patch/record/audit present-bytes (not the self-describing subset's three
`u32` zero lists), the branch byte, the v40–v64 report/advisory tails, and
the always-present references byte. The `BLOB` body is the REAL client
shape: `hash(32) + u64 len + raw bytes` (no inner `put_bytes` prefix — the
contracted prefix never parsed a real daemon). The warm tile stream patches
the PREVIOUS output (`reassemble_warm`: resize to `final_size`, apply tiles,
verify `image_hash`) — never a zeroed buffer. The dylib rows lower from the
tbd stubs the request resolves (`HBR-0735` on an unresolvable name or an
unparsable stub; a resolved `.dylib` binary refuses — no export-trie parse).
The config ident rides EMPTY for byte-parity: the one-shot CLI never names
the config ident, so the ad-hoc signature's identity string is empty and the
resident lane must send the same.

Conformance: the recorded frames under `fixtures/pgrd/` are the spec-authored
bytes (the independent encoder `scripts/pgrd_wire_spec.py` — two
implementations of one spec agree); the REAL-daemon lane (`pgrd` built from
the pinned commit on Linux, the CI job's daemon lane) runs the handshake +
cold link + warm relink byte-identity + crash-intactness pins
(`crates/hbr-link/tests/real_pgrd.rs`, feature `real-pgrd`, `HBR_PGRD` socket
path + `HBR_PGR` one-shot binary).
