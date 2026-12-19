# hobereau doc (HM-114)

`hobereau doc build` turns a target's sources into documentation as
cached graph actions: the symbol graphs are extracted with the real
compiler surfaces (`swiftc -emit-symbol-graph` for Swift, `clang
-extract-api` per C-family translation unit), `docc convert` runs the
real Apple docc compiler over the detected `.docc` catalog, and the
output tree is a deterministic artifact — keyed in the A.6 `doc` domain
over input digests, so an unchanged target replays from the cache like
any compile action.

## Building

```sh
hobereau doc build --target <name> [--base-path /docs] [--symbol-graph-only] [--repo PATH]
```

The verb loads the project through the real lowering, resolves the
target, and plans three kinds of actions into `build/docs/<target>`:

- one `swiftc -module-name <m> -emit-symbol-graph
  -emit-symbol-graph-dir build/docs/<target>` extraction over the
  target's Swift sources (the graph lands as
  `<module>.symbols.json`);
- one `clang -extract-api --extract-api-output-path
  build/docs/<target>/<stem>.symbols.json` per C-family source;
- one `docc convert <catalog> --output-path
  build/docs/<target>/output --diagnostics-file
  build/docs/<target>/diagnostics.json --additional-symbol-graph-dir
  build/docs/<target>` over the detected catalog.

The convert depends on the extraction actions and carries their keys,
so an extraction rekey rekeys the convert — the early-cutoff discipline
of every other action graph in the repo. Every action runs through the
single process seam and reads its declared output back into the
content store; a missing output fails closed (`HBR-0637`), never an
empty cached payload.

On a host without the `docc` binary the verb refuses typed (`HBR-0633`)
before planning — the risk row's probe — never a faked convert. The
toolchain identity keys the actions through the resolved `swiftc` /
`clang` / `docc` binaries' content digests: the docs' cache keys drift
exactly when the binaries that produce them drift.

## Static hosting

`--base-path /docs` applies the deterministic static-hosting transform
to the convert output tree: every root-absolute reference in the text
files (`.html`, `.js`, `.json`, `.css`) — HTML attribute values, JS
strings, JSON values and unquoted `url(...)` in CSS — is rewritten to
the base-path-prefixed form. Binary assets pass through byte-identical,
already-based references stay untouched (the pass is idempotent), and a
tree digest is equal across hosts (A2). An invalid base path refuses
typed (`HBR-0636`) before any tree is touched. The FENCE holds: no
hosting service — the transform prepares a tree for whatever static
server you already run.

## Symbol-graph-only docs

A target without a `.docc` catalog still produces documentation when
`--symbol-graph-only` is requested (A3): the verb synthesizes a minimal
catalog (`Info.plist` with the module identity, deterministic bytes)
into `build/docs/<target>/<module>.docc`, the convert consumes it with
the extracted symbol graphs riding
`--additional-symbol-graph-dir`. The synthesis refuses nothing else:
an existing catalog without an `Info.plist` refuses (`HBR-0634`), two
catalogs under one target refuse ambiguous (`HBR-0635`), and a target
with no compilable sources refuses (`HBR-0638`).

## Previewing

```sh
hobereau doc preview --target <name> [--symbol-graph-only] [--repo PATH]
```

Runs the extraction half, then hands the real `docc preview` argv to
the driver in the foreground — the preview server is docc's own, and
hobereau hosts nothing itself (the FENCE). On a host without `docc`
the probe refuses typed (`HBR-0633`).

## The report

`doc build --json` emits the `docc-build-report-v1` document: the
catalog (detected or synthesized), the output dir, the action ids and
content-addressed keys, the toolchain fingerprint, the hosting
rewrite counts and the output tree digest. Two builds of an unchanged
target produce the identical digest.
