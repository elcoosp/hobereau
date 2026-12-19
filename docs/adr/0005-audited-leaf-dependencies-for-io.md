# ADR-0005 — audited leaf dependencies replace subprocess/FFI I/O tricks (D5)

Status: accepted (HM-03, decision D5). v1 forbade all FFI, which forced
reflink through a `/bin/cp -c` subprocess spawned once per copy on
unpredictable volumes (finding F6) and left durability policy unexpressible.
Decision: first-party `unsafe_code = forbid` stays, but audited leaf
dependencies are allowed where Apple formats or kernel interfaces require
them: `reflink-copy` for per-volume clonefile, `rustix` for sockets,
`zstd` for compression, `notify` for file watching. Every addition is
justified in the PR body and passes `cargo deny` (G4). Consequences: HM-05
replaces the `cp -c` helper with an in-process per-volume capability probe
and gains an explicit durability policy; the approved-dependency list in the
workspace manifest grows one justified comment at a time.
