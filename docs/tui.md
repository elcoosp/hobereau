# The terminal dashboard and `--progress` modes (HM-104)

hobereau's dashboard: a live, accessible build view built on the single
observability seam — the same journal every build writes feeds the
ratatui UI, the non-TTY fallbacks and the replay clock. One fold
(`hbr-tui::DashboardModel`), many renderers: graph status, parallel
lanes, running commands, grouped navigable diagnostics, cache stats.
The pins render deterministically on ratatui's `TestBackend`, so every
dashboard behavior is provable on Linux without a TTY.

## `tui --replay <journal>`

Replays a recorded journal (schema-1 NDJSON, as any build writes under
`<cache>/journals/`) with proportional timing: each entry's pause is the
recorded gap divided by `--speed` (default 1.0, `--speed 10` = 10x).
The replay preserves the recorded order and proportions exactly.

On a TTY the dashboard draws full-screen (alternate screen, raw mode)
with the keybindings `c` cancel, `r` retry-failed, `j`/`k` move the
diagnostic-group selection, `q` quit; the cancel key ends the session
with the documented interrupted code (A.11: exit 130). On a non-TTY the
`--progress` mode renders instead — plain lines, a schema-versioned
JSON object or `[k/n]` progress lines, all without escape sequences.

```sh
hobereau tui --replay ~/.cache/hobereau/journals/<build-id>.ndjson --speed 10
hobereau tui --replay <journal> --progress plain
```

## `--progress auto|tui|plain|json|ninja`

`auto` (the default) resolves by the TTY answer: a TTY renders the
dashboard, a non-TTY falls back to plain line mode (HM-104 A2: "Non-TTY
output falls back to plain line mode without escape sequences"). `plain`
renders the settled state as deterministic ASCII lines; `json` emits one
`hbr-tui-progress-v1` object; `ninja` emits `[k/n]` lines.

## `tui --attach`

Queries the running daemon's status over its real Unix-socket client
seam and prints the `daemon-status-v1` document; with no daemon
listening the refusal is typed (`HBR-2303`) and names the socket.
Streaming a live daemon build into the dashboard is the follow-up
reported in the HM-104 drift section.
