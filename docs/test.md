# The test flow (HM-91, HM-92)

Test orchestration landed with HM-91: `hbr-test` builds and runs XCTest
suites without xcodebuild building them. This entry is the user-facing
summary; the architecture stays in `docs/ARCHITECTURE.md` and the plan in
`milestones/HM-91.md`.

## What it does

A test bundle target (the `.xctest` product) plans its build through the
same seams every other product uses — nothing is special-cased for tests.
Testability rides the real `hbr-compile` settings-to-flags catalog
(`ENABLE_TESTABILITY=YES` lowers to `-enable-testing` through the
catalog's own row), the XCTest framework search paths ride the same
catalog's `FRAMEWORK_SEARCH_PATHS` lowering (`-F` per directory, the
platform's `Developer/Library/Frameworks` directories), and an
app-hosted suite declares `TEST_HOST`/`BUNDLE_LOADER`, whose link-side
consult rides `hbr-bundle`'s real loadable-bundle consult (`MH_BUNDLE`
plus `-bundle_loader`).

The generated `.xctestrun` document is the format-version-2 plist the
`xcodebuild.xctestrun(5)` man page documents: `TestPlan`,
`TestConfigurations` and `__xctestrun_metadata__` at the top level, the
per-target keys (`BlueprintName`, `TestBundlePath`, `TestHostPath`,
`UITargetAppPath`, the environment dictionaries, the destination-artifact
trio) verbatim. The bytes write and parse over the workspace's
deterministic plist engine, and the structure pins against recorded
Xcode-produced samples (`fixtures/test/` carries the provenance).

A UI test runner assembles from the platform's `XCTRunner.app`: the tree
copies through `hbr-fs`'s copy seam, the runner's bundle identifier
rewrites through `hbr-bundle`'s Info.plist machinery, the built test
bundle embeds under `Contents/PlugIns/`, and the suite re-signs through
`hbr-sign`'s real ad-hoc sealing seams — the embedded bundle first, then
the runner's deep re-seal (HM-82's inside-out order). The macOS lane is
the assembled-and-re-sealed layout; the iOS-simulator flat layout stays
the recorded lane (the delegation runs there).

Test selection (`-only-testing`/`-skip-testing`) maps to the document's
`OnlyTestIdentifiers`/`SkipTestIdentifiers` keys — one identifier in both
lists refuses typed (`HBR-1709`) before any run. The delegation itself
rides the sanctioned `hbr-exec` `ToolDriver` seam: the macOS lane spawns
`xctest`, the simulator and device lanes spawn `xcodebuild
test-without-building -xctestrun <document> -destination <spec>`. The
runner's result lines parse into pass/fail/skip outcomes with their
durations, and the results report through the events model: pass and fail
ride the `action_start`/`action_end` events in the `xctest` domain, a
failure's `file:line` location rides a registered `HBR-1704` diagnostic
event, and a skip rides the journal's extension mechanism
(`test_skipped`) losslessly.

## Swift Testing (HM-92)

First-class swift-testing support rides the same events model. The
runner's JSON event stream — the `--event-stream-output-path` output the
ABI document (`swift-testing`'s `Documentation/ABI/JSON.md`) specifies —
parses line by line: the `{version, kind, payload}` envelope, the
test-manifest records (`kind: "test"`, which are the discovery-via-list
reading), and the documented event kinds. The ABI is versioned and the
reader gates on it (`0`, `6.3`, `6.4`, `6.5` read; anything newer refuses
typed before any payload is read); unrecognized event kinds are ignored
line-by-line, exactly as the schema document instructs. The mapped
events: case starts and ends ride the action events in the
`swift-testing` domain (content-derived keys), a failing issue rides the
registered `HBR-1704` diagnostic with the issue's source location, a
skip rides the `test_skipped` extension, and the run boundaries,
cancellations and value attachments ride extensions losslessly.

CI-grade orchestration around the run: sharding buckets test ids by the
content hash (BLAKE3 over the id, modulo the shard count) — deterministic
by construction, the union of shards equals the full set with no overlap,
and each shard's ids spell the ordinary `-only-testing` selection the
delegation lane already consumes. `--affected` selects the test targets
whose transitive dependency closure includes a changed file, walking the
real build graph (`hbr-graph`'s validated `ActionGraph`) — the changed
tokens mark the actions that read them, the dependents closure follows
the graph's own edges upward, and a target declares its member actions
(the planner's ids, never invented nodes). Retry re-runs a failing suite
through the same delegation seam and flags every fail-then-pass case
flaky with all attempts' outputs preserved in the report (the compact
trace rides a `test_flaky` extension), and a case that overran the
`timeLimit` its manifest record declared rides a registered observation
diagnostic. The runnable demo is `examples/swift_testing.rs` (every lane
replays the recorded shapes on any host).

## Coverage and sanitizers (HM-93)

The coverage lane configures the run environment with the hermetic
`LLVM_PROFILE_FILE` pair (`coverage_run_env` over the sanitized base),
merges the run's profraw inputs through the documented `llvm-profdata
merge -sparse` argv and exports through the documented `llvm-cov
export` argv — both spawn through the sanctioned `ToolDriver` seam —
and parses the export's JSON shape (`llvm.coverage.json.export`,
version 3.1.0: `data[0].files` with `filename`, `segments` and
`summary`) into the typed model. The coverage prefix maps map the
recorded paths (the recording's work directory, SDK and toolchain
roots) onto repo tokens — longest matching prefix wins, an unmatched
path passes through unchanged — and the renders emit deterministic
text on every host: the mapped-JSON schema
(`hbr-test.coverage.mapped-v1`), the lcov tracefile (the `DA` table
derives from the segments, `LF`/`LH`/`FNF`/`FNH` stay self-consistent
with it), Cobertura 1.9 XML (six-decimal fixed rates, `timestamp="0"`
— nothing wall-clock enters a rendered artifact) and an HTML summary.
Percents are per-mille integers everywhere (floor of `covered * 1000 /
total`): no float rounding enters a threshold compare. The thresholds
gate the export's own recorded summary (`evaluate_thresholds`, the
typed `HBR-1717` when a floor is unmet), and the diff lane narrows the
report to the changed lines a real `git diff -U0 --no-color <base>`
names (the argv plans through the same seam; the unified-diff reader
walks `diff --git` sections and `@@ -l,c +l,c @@` hunk headers, a
hunk outside a section refuses `HBR-1721`).

The sanitizer lane refuses the thread sanitizer beside another
sanitizer before any run is planned (`SanitizerSet`, the typed
`HBR-1718` — the compiler refuses the runtime pair the same way),
resolves the runtime dylibs per SDK through the clang-rt darwin naming
(`libclang_rt.<asan|tsan|ubsan>_<osx|ios|iossim|...>_dynamic.dylib`,
an unknown SDK refuses `HBR-1719`), embeds them into the runner
bundle's `Contents/Frameworks/` (fail-closed through the real
`hbr-compile::clang_resource_dir` seam: every required runtime must
exist before the first copy, a missing runtime refuses `HBR-1720`),
and plans the `install_name_tool` rpath changes the macOS lane runs
(one `-add_rpath` for the bundle-relative Frameworks dir, one
`-change` per embedded library from its toolchain source path onto
`@rpath`). The Main Thread Checker's injection rides the
`DYLD_INSERT_LIBRARIES` pair the test environment carries. The
runnable demo is `examples/coverage_export.rs` (the recorded export
replays through mapping, rendering, thresholds and the diff lane on
any host); the real-tool seams (a fresh merge+export that must match
the recorded fixture through the prefix map, a real git diff over a
scratch repository) run as the corpus-gated `#[ignore]` tests.

## Reports, history and xcresult (HM-94)

The report lane builds one `TestReport` (the `hbr-test.report-v1`
JSON schema, additive and versioned) over the run lane's parsed
outcomes — the xctest identifiers split into suite and case — and
renders everything CI needs: the JUnit XML (one `testsuite` per suite
with the `tests`/`failures`/`errors`/`skipped`/`time` attributes, one
`testcase` per case with its failure or skip child, XML-escaped), the
GitHub workflow annotations (one `::error` per failed case with the
`title`/`file`/`line` properties — the escapes are the runner's own
documented sequences: `%`→`%25`, ``→`%0D`, `
`→`%0A` in data plus
`:`→`%3A`, `,`→`%2C` in property values, `%` first), and the Markdown
step summary. The schema validator (`validate_junit`) reads a JUnit
document back element by element and refuses any suite whose declared
counts disagree with the case elements below it — the A1 round-trip
pins render → validate → counts equal the source. The local history
lane appends one `hbr-test.history-v1` JSONL record per case and the
timing-based sharding balances the next run's shards over the recorded
durations (LPT: longest case first onto the lightest shard, ties to
the lowest index — deterministic, and every shard provably stays under
the mean plus the heaviest single case). The `.xcresult` compatibility
reader parses the modern `xcresulttool get test-results summary` JSON
(the bundled schema's twelve mandatory keys are the version gate — a
summary missing one refuses typed) and yields the source's own pass
and fail counts; it is read-only, the FENCE keeps no xcresult writer.
The runnable demo is `examples/junit_report.rs`.

## Diagnostic codes

The `HBR-1701`..`HBR-1721` block (append-only registry, `hbr-test`):
HM-91's unreadable and invalid `.xctestrun` document refusals, the
invalid target description, the failed test case, the unreadable result
output, the host-lane execution refusal, the execution failure, the
runner-assembly failure and the contradictory selection; HM-92's
unsupported stream version (the ABI gate), the unreadable stream line,
the invalid shard plan, the invalid affected graph, the invalid retry
policy and the time-limit overrun; HM-93's unreadable coverage export,
the unmet coverage threshold, the unsupported sanitizer combination,
the unknown SDK, the missing sanitizer runtime and the unreadable
unified diff; HM-94's unreadable report, the unreadable history and
the version-gated xcresult summary refusal.

## Not yet in this release

The real
`xcodebuild`/`xctest` spawns and a live simulator session are the
macOS-lane runs; the recorded replay lane carries the protocol behavior
on every host.
