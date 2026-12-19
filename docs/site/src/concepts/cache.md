# Cache tiers

Outputs land in the content-addressed store under one of two tiers:

- **`local`** — the on-disk CAS at `<cache>/cas/v1` (the cache
  directory the [configuration reference](../reference/config.md)
  names as `cache.dir`). Hits are verified against the stored digest
  on read when `cache.verify` is on.
- **`remote`** — a remote cache backend (the REAPI-compatible service
  of the v0.7 train and the reference `hbr-casproxy` server). Remote
  entries are downloaded, digest-verified and promoted into the local
  tier; a verified hit is recorded as a `cache_hit` event with the
  tier in the journal.

The tiers are visible in the journal: `cache_hit`/`cache_miss` events
carry the tier consulted. `hobereau cache prefetch --plan
hobereau-plan.json` warms the local tier from the remote one for a
plan's action keys — in parallel, bounded by `--jobs`, verifying every
entry as an `OutputManifest` before it lands.

A cache hit means the action did not run: the recorded `cost_ms` of
its last real run is the time saved (the HM-64 accounting the
[profiling](../reference/cli.md) surface sums). An action whose key is
not in the cache runs and reports `cache_miss` — the [action keys](keys.md)
page explains what the digest covers.
