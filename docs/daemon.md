# The resident daemon (HM-56)

The `daemon` command and the resident `hobereaud` process (ADR-0009, D9)
landed with HM-56. This entry is the user-facing summary; the architecture
stays in `docs/ARCHITECTURE.md` (A.5/A.11) and the plan in
`milestones/HM-56.md`.

## What it does

A per-repo resident process keeps the expensive front half of a build
warm — the stat cache, the toolchain probe and the parsed config snapshot —
while disk stays the source of truth (P4): every request re-validates the
tracked files (`hobereau.toml`, `Package.swift`, `project.pbxproj`)
through the real stat cache, and any doubt invalidates the entry instead
of trusting it.

`hobereau build` consults the daemon first. With a compatible daemon the
build is hosted there (the child build runs the same binary with the
no-daemon guard, its stderr streams through the socket live, and its
stdout is returned verbatim — the daemon-hosted build's report and output
tree are byte-identical to the in-process build, modulo the per-run
`build_id`/journal provenance). With a missing or incompatible daemon the
client falls back to the identical in-process build.

## The commands

- `hobereau daemon status` — the `daemon-status-v1` document: protocol
  version, pid, uptime, the build counters (the evidence a build really
  ran in the daemon), the warm-state repos and the compaction cap.
- `hobereau daemon stop` — clean exit; the socket and the lock files are
  removed.
- `hobereau daemon logs --tail N` — the daemon's lifecycle log ring.

## Protocol v1

Length-prefixed serde frames (u32 LE length + JSON) over a unix socket in
a mode-0700 runtime directory, a `PROTO_VERSION` handshake (currently 1),
and streaming `output` frames during a daemon-hosted build. A protocol
version mismatch stops the stale daemon and restarts it transparently
(the public `HBR_DAEMON_PROTOCOL_VERSION` knob pins a rollback).

## Security

The socket directory is created and kept at mode 0700, and every
connection's kernel credentials (`SO_PEERCRED`) are checked: a peer whose
uid differs from the daemon owner is refused (`HBR-1803`). A single
instance per runtime dir is enforced by an exclusive non-blocking flock
(`HBR-1802`); a crashed daemon's stale socket is removed by the next
start.

## Environment knobs (additive, `HBR_*` layer)

- `HBR_NO_DAEMON` — skip the consult, build in-process (also the guard
  that keeps the daemon-hosted child from consulting again).
- `HBR_DAEMON_SOCKET_DIR` — runtime directory override (default
  `<repo>/.hobereau/daemon`).
- `HBR_DAEMON_IDLE_SECS` — idle-exit budget (default 300).
- `HBR_DAEMON_PROTOCOL_VERSION` — pin the protocol version (rollback).
- `HBR_DAEMON_MEMORY_CAP` — warm-state compaction cap in bytes (default
  256 MiB).

## File watching (`build --watch`, HM-57)

`hobereau build --watch` runs the build as a cancellable subprocess under
a real platform file watcher (`notify`: inotify on Linux, FSEvents on
macOS, kqueue on the BSDs) and rebuilds on change. The watcher debounces
and coalesces: an editor atomic save (write temp, rename over) produces
exactly one invalidation for the target; a burst within the debounce
window is one rebuild trigger; a flood past the threshold (a branch
switch) collapses into a single full rescan; and an overflow or
dropped-event signal forces a full stat revalidation through the real
stat cache, so a stale build is impossible (`HBR-1809`).

A relevant change during an in-flight build cancels it (the whole process
group is signalled through the sanctioned `hbr-exec` kill site,
`HBR-1010`) and restarts it. The loop persists until a build fails (the
last exit code propagates) — fix the error and re-run. The build child
carries the `HBR_NO_DAEMON` guard so it never re-consults the daemon (the
watch loop owns the rebuild decision). A watcher that cannot start (the
kernel inotify watch limit, a missing root) is the typed `HBR-1810`; run
the build without `--watch` instead.

## What comes next

The no-change fast path that serves `up to date` from the warm state
(HM-58) — the daemon's state map and compaction, plus the HM-57 watcher,
are the foundation it builds on.
