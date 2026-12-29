# Versions

Every released minor (generated from the milestone front matter:
a release lists exactly when all of its milestone rows are done).
The current train renders this site; older trains link their
tagged source tree.

| version | milestones | reference |
|---|---|---|
| v0.1 | 33 | [reference set](reference/config.md) |
| v0.2 | 22 | [reference set](reference/config.md) |
| v0.3 | 10 | [reference set](reference/config.md) |
| v0.4 | 12 | [reference set](reference/config.md) |
| v0.6 | 9 | [reference set](reference/config.md) |
| v0.8 | 14 | [reference set](reference/config.md) |
| v0.9 | 8 | [reference set](reference/config.md) |
| v1.0 | 1 | [reference set](reference/config.md) |

The selector regenerates with `cargo xtask docs-site generate`; the
staleness check (`cargo xtask docs-site check`) fails CI when the
committed page no longer matches the plan state.
