# ADR-0013 — peregrine firewall v2: consume the mature CLI, never patch it (D13)

Status: accepted (HM-03, decision D13). The v1 firewall predates peregrine's
maturity (finding F15): peregrine is at v0.22 with `-dependency_info`,
`--time-json`, `--trace`, `-map`, `-verify`, `-why_*`, `-cache` and a resident
daemon. Decision: hobereau consumes the CLI feature list from Architecture A.9
directly; the `pgrd` resident client (HM-59) is an independent frame codec
tested against recorded frames, hard-gated on `PROTO_VERSION` and a pinned
release tag in `peregrine.lock`; upstream gaps (LTO rejection, `-interposable`,
partial x86_64 coverage) are recorded as typed diagnostics and PR drift notes,
and hobereau never patches peregrine. Consequences: HM-27 widens the v1
`PeregrineLinker` far beyond the ld64-shaped argv subset.
