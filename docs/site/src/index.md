# Welcome

hobereau is the hermetic, byte-reproducible build orchestrator for
Apple-platform projects: it imports the project (SwiftPM packages and
`.xcodeproj`), plans the actions, runs them through pinned tool surfaces
and caches every output in a content-addressed store. The same plan
builds the same bytes on a macOS workstation and on a Linux CI host.

Every command below is the real `hobereau` binary. The snippets on this
site are executed against the pinned fixture project in CI (the
`docs-site snippets` job), so a snippet that stops running fails CI the
same way a stale reference page does.

```sh
hobereau --version
```

Start with the concepts (what makes a build hermetic and how cache keys
work), the how-tos for the workflow you are automating, and the
reference pages — the CLI reference, the configuration schema, the
diagnostic registry and the journal event schema, all generated from
code and checked for staleness on every CI run.

The project is developed at
[github.com/elcoosp/hobereau](https://github.com/elcoosp/hobereau);
the [compatibility](compat.md) page records what is proven against the
upstream peregrine linker and the Apple tools, and the [ADR
index](adrs.md) links every architecture decision record in the
repository.
