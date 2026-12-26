# The Build Server Protocol server (HM-106)

`hbr-bsp` makes SourceKit-LSP — and therefore every editor that speaks BSP
— consume hobereau's own graph instead of a mirror build description.
This entry is the user-facing summary; the wire types live in
`crates/hbr-bsp/src/proto.rs` and the plan in `milestones/HM-106.md`.

## Commands and discovery

`hobereau bsp` starts the JSON-RPC 2.0 server over stdio (the LSP base
protocol framing). On startup it opens the workspace through the real
importer (`Package.swift` → `hbr-swiftpm`, `.xcodeproj` → `hbr-pbxproj`)
and lands the two discovery files a client reads:

- `buildServer.json` at the workspace root;
- `.bsp/hobereau.json` under the workspace root.

An existing discovery file is left byte-for-byte untouched: a client (or
a recording harness) owns it when it overrides the spawn argv. A root
that carries no importable project refuses typed (`HBR-2101`) before any
file is written; an unwritable root refuses `HBR-2106`.

`hobereau compdb [--out PATH]` exports the clangd compilation database
(default `build/compile_commands.json`): one entry per C-family TU
(`.c`, `.cc`, `.cpp`, `.cxx`, `.m`, `.mm`) of the real target table, each
argv the `hbr-compile` factory output with the hermeticity tokens
resolved, validated against the compilation-database shape before the
atomic write (`HBR-2107` / `HBR-2106` on refusal).

## Methods served

| Method | Shape |
|---|---|
| `initialize` / `build/initialize` | server identity (`hobereau-bsp`), `compileProvider`, `sourcesProvider`, `inverseSourcesProvider`, the `sourceKit` data block (`sourceKitOptionsProvider`, `prepareProvider`) |
| `workspace/buildTargets` | the real target table, sorted by URI |
| `buildTarget/sources` | the target's files as integer `SourceItemKind` `1` items with `generated: false` |
| `buildTarget/prepare` / `sourcekit/buildTarget/prepare` | validates the named targets |
| `buildTarget/compile` | rides the daemon client seam; a missing daemon refuses typed (`HBR-2110`) as a failed `build/taskFinish`, never a fake run |
| `textDocument/sourceKitOptions` / `sourcekit/textDocument/sourceKitOptions` | the planned Swift/clang argv with every `@repo` / `@sdk` / `@derived` anchor and repo-relative path resolved, plus the queried Swift file as the primary input |
| `textDocument/registerForChanges` | registers a file (or every file of a target) for option-change pushes |
| `build/sourceKitOptionsChanged` (notification) | the recomputed options for each registered affected file whose argv actually changed |
| `shutdown` / `build/shutdown`, `exit` / `build/exit` | clean connection close |
| `build/taskStart`, `build/taskProgress`, `build/taskFinish` (notifications) | the event model folded into BSP task progress |

Unknown methods answer JSON-RPC `-32601` (method not found) with the
registry code in `data`; malformed params answer `-32000` carrying
`HBR-2105`. A message the server cannot parse never panics; the stdio
loop exits 1.

## Hermeticity

The planned argv is hermetic by construction (`@repo`/`@sdk` anchors,
repo-relative paths); `sourceKitOptions` is the same planned argv with
the tokens resolved against the session's roots, so an editor never sees
a host-specific anchor. Document URIs are matched against the canonical
workspace root (symlinked checkouts and macOS `/var` vs `/private/var`
resolve); a `..` traversal, a URI outside the root or a file no target
owns refuses `HBR-2103`.

## Verification

- A1: a real `sourcekit-lsp` (Apple Swift 6.3) conversation recorded
  through a framing proxy replays against the session and reproduces the
  recorded frames (`tests/fixtures/hm106_session_real_v1.json`, golden
  `tests/goldens/hm106_replay_real_v1.txt`).
- A5: `tools/bsp/record-session.sh` drives the live `sourcekit-lsp` over
  a scratch copy of `examples/hello-macos` with `hobereau bsp` as the
  build server and asserts a semantic diagnostic plus a cross-module
  go-to-definition (`Foundation.swiftinterface`).
- Diagnostics `HBR-2101`..`HBR-2110` are registered in
  `crates/hbr-diag/registry.toml`.
