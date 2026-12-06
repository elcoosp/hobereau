# ADR-0014 — agent-first interfaces: MCP, schema-versioned JSON, stable codes (D14)

Status: accepted (HM-03, decision D14). Coding agents are first-class users of
a build tool in 2026, but v1 had no machine-facing surface beyond `--json`.
Decision: the agent-facing surface is part of the product — an MCP server
(HM-108), schema-versioned JSON on every command, stable HBR codes as handles
for `explain`/`why` (HM-109), and append-only CLI/JSON contracts so tooling
can rely on them (principle P10). Consequences: schema freezes land with
HM-125 (G8), and every new command ships its JSON schema additively.
