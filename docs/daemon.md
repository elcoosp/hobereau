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
- `HBR_NO_FAST_PATH` — paranoid bypass: skip the no-change fast path and
  always re-validate plus re-host the build child (HM-58; audit a suspected
  stale up-to-date).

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

## No-change fast path (HM-58)

A no-change rebuild is near-instant. The daemon holds a build fingerprint
over four inputs the plan names — the watcher's state generation, the
toolchain fingerprint, the manifest/config digests and the env whitelist —
and answers `up to date` in O(1) when the fingerprint matches the
last-recorded one and the watcher has delivered no events since. The
consult stats nothing and spawns no build child: the client sees a no-op
exit 0 and the matching fingerprint echoed on stderr.

The fingerprint is the equivalence gate. A watcher invalidation bumps the
state generation (the `Invalidation` seam), a manifest re-validation that
sees new bytes changes a digest, and a changed whitelisted env value
(`DEVELOPER_DIR`, `SDKROOT`, …) changes the env digest — each busts the
fingerprint and forces a real build, never a stale up-to-date. The
`HBR_NO_FAST_PATH=1` paranoid bypass skips the fast path entirely (always
re-validate and re-host the build child) so an operator can audit a
suspected stale answer.

The cold-CLI path (no daemon) does the same: a parallel stat pass over the
tracked project files computes the fingerprint and compares it to the
last-build record; on a match the scheduler is skipped — zero tool
invocations and zero content hashing (the `StatCache`'s `rehashes` is
unchanged because the `(mtime, size, inode, dev)` tuples match the cached
entries). A lowered-model cache keyed by the project file digests skips
re-parsing `Package.swift` / `project.pbxproj` on a no-change rebuild,
invalidated by exactly the files and settings the lowered artifact depends
on.

## What comes next

The perf gate that checks the no-op budget against the ledger (HM-65) and
the deeper cold-CLI pipeline integration (a persisted `StatCache` and
last-build record so the cold fast path serves `up to date` from disk, not
just from a warm in-process cache) — the HM-58 fast-path nouns and their
pins are the foundation those build on.
