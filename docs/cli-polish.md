# CLI polish (HM-116)

The v0.8 developer-experience row: completions, man pages, did-you-mean,
help topics, the registry-wide explain, `doctor --fix`, the config
get/set/edit surface, the `env` report, the no-args status screen and the
explicit `upgrade` command.

## Completions and man pages

The scripts and roff pages generate over the real `Cli::command()` tree,
so they follow the A.11 surface automatically — a new subcommand appears
in the next generated script with no hand-maintained list.

```sh
# one of the five shells: bash, zsh, fish, elvish, powershell
hobereau complete bash > ~/.local/share/bash-completion/completions/hobereau
hobereau complete zsh > "${fpath[1]}/_hobereau"
hobereau complete fish > ~/.config/fish/completions/hobereau.fish

# man pages (one per subcommand, named hobereau-<sub>(1))
hobereau complete bash >/dev/null   # scripts are stdout; see completions.rs
```

The dynamic value completion rides `hobereau complete-words -- <words>`
(one candidate per line on stdout): `--target` and `--scheme` complete
from the real project lowering, `-destination` completes the xcodebuild
destination strings the project's platforms spell, and the fixed-value
flags (`--profile`, `--progress`, `--linker`, `--format`, `--host`)
complete from the surface. A project that cannot load offers no
candidates; completion never errors.

## Did-you-mean

A mistyped subcommand (`hobereau plam`) or flag (`hobereau build
--dryrun`) suggests the closest valid one — Damerau-Levenshtein over the
real command tree's names — and exits 2 (usage). A word nothing
resembles suggests nothing.

## Help topics

`hobereau help` renders the root help plus the topic index;
`hobereau help <topic>` renders one of `topics`, `exit-codes`, `config`,
`completions`, `diagnostics`, `network`; `hobereau help <subcommand>`
renders that subcommand's own help. An unknown topic refuses typed
(`HBR-0923`) with the closest hint.

## Explain

`hobereau explain HBR-xxxx` prints the registry long text (code, name,
owning crate, message, remediation) and dispatches BEFORE the pipeline
stage — it answers even when the manifest is exactly what is broken.
Every registered code is provable: the HM-116 suite iterates the whole
registry through the real surface.

## Doctor --fix

`hobereau doctor --fix` applies the safe fixes after the report: the
cache-directory repair (create with owner-only permissions) and the
stale daemon socket cleanup (the daemon crate's own `stale_files` flock
probe decides liveness — a live daemon is never touched). Every other
check reports `no_safe_fix`; `--dry-run` reports the would-fix without
touching anything.

## Config get/set/edit

`hobereau config get|set|edit|list` edits the user layer only
(`~/.config/hobereau/config.toml`): a `set` validates the value by
resolving the stack with it as the CLI override, writes through the
lossless TOML editor + the atomic seam, and the manifest and `HBR_*`
env keep their precedence. `config edit` spawns `$EDITOR` (or
`VISUAL`) over the file through the sanctioned process seam; a missing
editor refuses typed (`HBR-0927`).

## Env and the status screen

`hobereau env` prints the `hobereau-env-v1` report (versions, paths,
effective config, the network policy) with zero subprocesses. The
no-args status screen answers `hobereau` with no subcommand: version,
project, cache, daemon, and the policy line — exit 0, `--json` rides
`hobereau-status-v1`.

## Upgrade (the one networked command)

`hobereau upgrade` checks the latest release over the sanctioned process
seam (`curl`) and compares the tag against the running version;
`upgrade --apply` downloads the host archive
(`hobereau-<target>.tar.gz`, the HM-32 binstall layout), extracts it
through `tar` and replaces the running binary atomically (staged
sibling + rename). Nothing downloads without `--apply`; every other
command is offline by construction (the suite records zero network
requests for the read-only surfaces and exactly one for the upgrade).

## New registry codes

`HBR-0923` help topic unknown · `HBR-0924` config key unknown ·
`HBR-0925` config value invalid · `HBR-0926` config write failed ·
`HBR-0927` config editor unavailable · `HBR-0928` upgrade check failed ·
`HBR-0929` upgrade apply refused · `HBR-0930` doctor fix failed.
