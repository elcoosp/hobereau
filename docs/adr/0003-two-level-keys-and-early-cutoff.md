# ADR-0003 — two-level keys, constructive traces, dynamic graphs (D3)

Status: accepted (HM-03, decision D3). v1's static topological waves cannot
express the v1 acceptance line "a header edit invalidates exactly the
dependent TUs": discovered inputs (depfiles) are unknown before running, so
keys need a declared-input pre-key plus a verified discovered-input manifest.
Decision: two-level key lookup (pre-key over declared inputs finds a manifest
of discovered inputs, verified by re-hashing, HM-14), constructive-trace keys
(dependents keyed by dependency output digests, so early cutoff holds by
construction, HM-15) and post-run action expansion for module scans (HM-41).
Consequences: `hbr-graph` grows a state layer recording output digests and
rebuild `Reason`s, and the scheduler moves from waves to a bounded ready-queue
(HM-13).
