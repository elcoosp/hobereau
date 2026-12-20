# Support bundle and crash reports (HM-124)

The v0.9 debuggability row: `doctor --bundle` writes the redacted support
bundle, panics leave a crash report behind, and `issue` prints the
prefilled, non-sensitive issue URL. Nothing is ever sent automatically —
every flow ends in a file or a URL the user reviews and sends themselves.

## The bundle: doctor --bundle

```sh
# manifest + zip land in ./support-bundle
hobereau doctor --bundle

# explicit destination, plan.json and probes.json left out
hobereau doctor --bundle --bundle-out /tmp/hb --exclude plan.json --exclude probes.json
```

The bundle carries the recorded, redactable artifacts only: the version
and system-info report (`versions.json`), the user config
(`config.toml`), the last journals under the cache dir
(`journals/*.jsonl`), the tokenized plan dump (`plan.json`) and the
probe report the doctor cached (`probes.json`). `--exclude PATH` drops a
candidate non-interactively; the excluded names ride the manifest's
`excluded` list either way.

The flow is manifest-first: the zip opens with `manifest.json`, which
lists every carried file with its reason and size, so the user reviews
exactly what they are about to attach before anything leaves the
machine. The command dispatches before the pipeline stage on purpose — a
broken project is exactly when the bundle is needed, and the bundle
reads recorded artifacts, never the manifest.

The secrets layer decides (HM-79): every credential-shaped env value,
the home path and the username are registered with the redactor before
the scan, and a bundle byte that carries one refuses the whole write
(`HBR-0932`) — the scan runs before the zip exists.

## Crash reports

The binary installs the panic hook at startup. A panic in any command
writes `crash-<stamp>.json` into the working directory — the panic
message, the captured backtrace and the last 200 journal events in
recorded order — and prints the `HBR-0933` internal-error diagnostic
naming the report file. The report file name derives from the events'
last timestamp or a stable counter, never a wall clock.

## The issue verb

```sh
hobereau issue --kind bug --title "plan crashes on nested xcconfig"
```

Prints the prefilled issue URL: the kind, the percent-encoded title, the
hobereau version and the OS/arch ride the query. The URL never carries a
path, a username or a secret (the pin scan covers it); the support
bundle attaches the reviewed detail.

## No network I/O

None of the doctor, bundle or crash flows spawns a process or opens a
socket — the egress pin holds at the module level and at the argv
surface (an injected driver records zero invocations across all three
flows).
