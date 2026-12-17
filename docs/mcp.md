# hobereau MCP server (HM-108)

`hobereau-mcp` makes hobereau a first-class tool for coding agents: a
Model Context Protocol server over the newline-delimited JSON-RPC 2.0
stdio transport. The roadmap itself is executed by an agent; the MCP
surface gives that agent — and any MCP client — the same verbs the CLI
serves, through the same real seams.

## Starting the server

```sh
hobereau-mcp [--root PATH]
```

The process reads one JSON-RPC 2.0 message per line on stdin and answers
one line per response on stdout, until the client hangs up (exit 0).
Point an MCP client at the binary; the `initialize` handshake negotiates
the protocol version (`2024-11-05` / `2025-03-26` / `2025-06-18`, the
newest answered for an unknown client version) and advertises the
`tools` and `resources` capabilities.

## Tools (twelve, read-only by default)

| Tool | Kind | Real seam |
|---|---|---|
| `build` | write | `hbr_cli::build_selected_with_cancel` — the real pipeline (scan, compile, link, bundle) with the MCP-owned cancellation token; the report carries the scheduler's `cancelled` count |
| `test` | read | the `hobereau test` verb through the real argv dispatch (`--list`, `--target`) |
| `list_targets` | read | `hobereau list --json` — the lowered target table, paged |
| `show_settings` | read | `hobereau show-settings --json` — the resolved settings stack |
| `why` | read | `hobereau why <query> --json` — the rebuild-reason chain over the state store and the journals |
| `diagnostics` | read | the latest (or named) build journal through the real `JournalReader`, its `Diagnostic` events paged |
| `clean` | write | the `hobereau clean` verb |
| `run` | write | `simctl launch --console-pty` through the real `hbr-device` seam; typed `HBR-2406` refusal when no device answers |
| `screenshot` | read | `simctl screenshot` into a sandboxed workspace path, PNG bytes served base64 |
| `explain_code` | read | the append-only diagnostic registry through the real `hbr_cli::explain::explain` seam |
| `doctor` | read | `hobereau doctor --json` — the toolchain probe |
| `profile_summary` | read | `hobereau profile <journal> --json` — the per-phase timings |

Every tool declares an `inputSchema` and an `outputSchema`
(`tools/list`); inputs validate before anything runs (`HBR-2409`), and
the schema document is golden-stable
(`crates/hbr-mcp/tests/goldens/hm108_tools_list_v1.json`).

## Write gating (A2)

The server is read-only until a human edits `.hobereau/mcp.toml` in the
workspace root:

```toml
[mcp]
allow = ["clean", "build"]
```

A write-capable tool not in the list answers the typed denial
`HBR-2402` (`isError: true`, the code and remediation in the structured
`data` field) — never a silent no-op, never an execution. A malformed
config fails closed (`HBR-2408`), keeping the read-only surface.

## Bounded, redacted outputs (A3)

Paged tools accept `page` and `page_size` (default 20, hard max 100) and
carry the `paging` object (`page`, `page_size`, `total`, `next_page`).
Every output walks through the HM-11 redactor: secrets registered at
session open (credential-bearing env variables) are scrubbed in their
plain, base64 and hex forms, and the absolute checkout root re-anchors
to `@repo/`. Long string fields truncate with a `[truncated]` marker.

## Cancellation (A4)

`notifications/cancelled {requestId}` cancels the in-flight build call:
the token the scheduler was built with cancels, the HM-13 sweep kills
the registered child process groups, and the response reports
`cancelled: true` with the scheduler's `cancelled` action count. The
serve loop reads (and answers) while a build is in flight, so the
cancellation lands the moment the notification arrives.

## Resources

- `hobereau://plan` — the deterministic plan dump
- `hobereau://diagnostics` — the latest journal's diagnostics
- `hobereau://docs/codes` — the diagnostic registry's codes
- `hobereau://journal/{build_id}` — one build journal (bounded to the
  last 200 entries, with `entries_kept`/`entries_total`)

## Diagnostics

The server's refusals live in the registry's `HBR-24xx` block
(`HBR-2401`..`HBR-2410`, the hbr-mcp block): malformed protocol
envelopes, the write-tool denial, unknown tools, sandbox escapes,
unreadable journals, unavailable devices, failed build launches,
malformed config, schema-invalid inputs and unknown resource URIs.
`hobereau explain HBR-2402` renders the long form.
