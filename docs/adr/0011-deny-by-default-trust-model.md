# ADR-0011 — scripts, plugins and macros are deny-by-default (D11)

Status: accepted (HM-03, decision D11). v1 rejected script build phases
outright (typed diagnostic), which is safe but binary. Decision: a trust
model (HM-52, spike S7) with three states — deny by default, sandboxed
declaration, trusted-by-digest — where every escalation is explicit, recorded
and keyed by content digest; sandbox technology choice is an ADR before any
execution path exists. Consequences: script phases and plugins fail closed
until HM-52 lands (release fence), and the execution layer (ADR-0001) must
surface the trust state per action.
