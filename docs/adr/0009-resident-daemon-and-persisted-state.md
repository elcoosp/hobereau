# ADR-0009 — resident daemon + watcher + persisted state for the inner loop (D9)

Status: accepted (HM-03, decision D9). v1 had no daemon and re-derived all
state from disk on every invocation, so the no-op rebuild path could never be
fast enough for the inner loop. Decision: a resident `hobereaud` (HM-56) with
file watching and invalidation (HM-57), a no-change fast path (HM-58) and
persisted per-repo state under `.hobereau/`; principle P4 keeps disk as the
source of truth, so the daemon is a cache that re-validates on every doubt.
Consequences: the scheduler and stat cache must be safe across processes and
threads (ADR-0004), and every fast path must pass the equivalence gate
(ADR-0012).
