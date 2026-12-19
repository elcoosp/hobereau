# Journal events reference

Generated from the real journal schema (`hbr_events`):
every journal line is an envelope — `schema`, `ts_ms`,
`build_id` — plus the typed event object, tagged by its `kind`
field. The schema is additive-only: newer readers accept older
journals, producers never mutate an existing kind's fields.

Known kinds (from `hbr_events::Event::known_kinds`):

- `build_start`
- `build_end`
- `action_start`
- `action_end`
- `cache_hit`
- `cache_miss`
- `fallback`
- `diagnostic`
- `action_reason`
- `action_expanded`
- `key_preimage`
- `tool_exec`
- `phase`
- `resource_sample`

An unknown `kind` rides `extension` and round-trips losslessly
(the payload fields are preserved verbatim).
