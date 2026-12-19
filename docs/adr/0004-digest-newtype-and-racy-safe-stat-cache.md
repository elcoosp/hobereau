# ADR-0004 — `Digest` newtype; `StatCache` is racy-safe, concurrent, persistent (D4)

Status: accepted (HM-03, decision D4). The v1 `StatCache` returns hex
`String`s from a single-threaded `BTreeMap` behind `&mut self`, keys on
`(mtime, size, inode)` only, and lives in memory — it blocks the scheduler,
has git's racy-index hole (an in-place write within one timestamp tick with
equal size and inode is served stale) and cannot feed a no-op rebuild.
Decision: `hbr-fs` gets a 32-byte BLAKE3 `Digest` newtype (HM-04) and the
stat cache is rebuilt on `&self` with sharded locks, entries keyed on
`(mtime, ctime, size, inode, dev)` plus a racy-window guard and a persisted,
versioned, checksum-framed file; corrupt files yield an empty cache plus a
diagnostic, never an error. Consequences: hex-string returns are replaced
across consumers, and the no-op fast path (HM-58) gets a durable warm-state
source.
