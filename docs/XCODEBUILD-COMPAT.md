# XCODEBUILD-COMPAT — the `hobereau xcodebuild` compatibility shim (HM-111)

<!-- sdk-stamp: 26.2 -->

The drop-in migration path for scripts and fastlane: `hobereau xcodebuild`
speaks the xcodebuild invocation shape — the flags, the actions, the
`KEY=VALUE` overrides, the `-list` and `-showBuildSettings` surfaces, the
`** BUILD SUCCEEDED **` / `** BUILD FAILED **` markers and the recorded
exit codes — and lowers every request through hobereau's real stack (the
`load_project` lowering, the compile/link/bundle pipeline, the settings
engine, the archive writer). Install it as `xcodebuild` on `PATH` with the
explicit opt-in below; nothing installs silently.

The discipline is the plan's P2 ("never silently skip") applied to the
xcodebuild argv: a flag the surface does not define refuses typed
(`HBR-2505`) with the fix on stderr — it is never dropped. An invocation
whose shape cannot be parsed refuses (`HBR-2506`) instead of guessing. A
project surface that cannot lower refuses (`HBR-2507`) instead of building
the wrong thing.

## Install the shim (opt-in, explicit path)

```sh
hobereau xcodebuild --install-shim ~/.local/bin/xcodebuild
```

The wrapper script execs the running `hobereau` binary's `xcodebuild`
verb. Installing over an existing hobereau shim is the idempotent
reinstall; a foreign file at the path refuses instead of being clobbered.

## Exit codes and markers

| Outcome | Marker | Exit |
|---|---|---|
| The action succeeded | `** BUILD SUCCEEDED **` (stdout) | 0 |
| The build/test action failed | `** BUILD FAILED **` (stdout) | 65 |
| A typed refusal (unsupported flag, incomplete invocation, unlowerable surface) | — | 2 |

Exit 65 is the recorded xcodebuild build-failure code every CI system keys
off. Exit 2 is hobereau's usage code — the recorded deviation, carried by
the refusal rows below. `-quiet` suppresses the shim's stderr chatter and
the pipeline's progress lines; the markers and the query output still
print.

## The compatibility table

One row per surface piece, with its status and the pin test (fixture)
that exercises it. The table is data: `COMPAT_ROWS` in
`crates/hbr-xcodegen/src/compat.rs` carries the same rows, and a test
fails if a flag handled in code lacks a row here (the A1 ratchet —
parity work is a table edit, never prose drift).

| Surface piece | Status | Fixture | Notes |
|---|---|---|---|
| -project | handled | b_build_succeeds_with_the_xcodebuild_markers | the .xcodeproj's parent lowers through the real manifest stack |
| -workspace | handled | b_workspace_selection_builds | the .xcworkspace's container walks for packages (the HM-55 shape) |
| -scheme | handled | b_archive_seals_the_scheme | the scheme filter rides the selection (one shared scheme per native target) |
| -target | handled | b_show_build_settings_json_matches_the_oracle_shape | the target filter narrows the query and the build |
| -configuration | handled | b_build_succeeds_with_the_xcodebuild_markers | Debug / Release, the canonical pair |
| -destination | handled | b_build_succeeds_with_the_xcodebuild_markers | recorded on the run; the simulator/device routing rides the device lanes |
| -sdk | handled | b_build_succeeds_with_the_xcodebuild_markers | the SDK selector (macosx default) |
| -derivedDataPath | handled | b_build_succeeds_with_the_xcodebuild_markers | the run's scratch root: journals, CAS and cache state land there |
| -resultBundlePath | handled | b_archive_seals_the_scheme | the .xcarchive output path for the seal action; the report bundle path for test |
| -quiet | handled | b_quiet_suppresses_the_chatter | the stderr chatter suppresses; the markers still print |
| -json | handled | a4_show_build_settings_json_matches_the_settings_oracle_shape | the machine rendering for the query surfaces |
| -list | handled | b_list_shows_targets_configurations_and_schemes | the recorded text shape; -json carries the project object |
| -showBuildSettings | handled | a4_show_build_settings_json_matches_the_settings_oracle_shape | the settings-oracle shape over the full catalog |
| KEY=VALUE | handled | b_key_value_overrides_reach_the_settings | the settings stack's CLI layer |
| build | handled | b_build_succeeds_with_the_xcodebuild_markers | the compile/link/bundle pipeline through the real seam |
| test | handled | b_test_without_test_targets_fails_honestly | the test runner; a project without test targets fails honestly with the fix |
| archive | handled | b_archive_seals_the_scheme | build + the real archive writer; identity read from the built Info.plist |
| clean | handled | b_clean_clears_the_derived_state | the pipeline's derived-state removal |
| (no action) | handled | no_action_defaults_to_build | the recorded default applies |
| --install-shim PATH | handled | b_install_shim_is_opt_in_and_refuses_to_clobber | the explicit opt-in; a foreign file at the path refuses |
| any other -flag | refused | a2_unsupported_flags_are_refused_with_a_fix | refused typed (HBR-2505) with the fix; never dropped |
| any bare word that is not an action | refused | a2_unknown_bare_word_is_refused | refused typed (HBR-2506); a script bug must fail loudly |
| repeated `-flag value` | handled | b_repeated_flag_takes_the_last_occurrence | the last occurrence wins (the recorded shim behavior) |

## The recorded shapes

- `-list` prints the `Information about project "…":` shape with the
  Targets / Build Configurations / Schemes sections and the recorded
  default-configuration sentence; `-list -json` prints one object with
  the `project` key (`name`, `targets`, `configurations`, `schemes`).
- `-showBuildSettings` prints per target the
  `Build settings for action … and target …` header and the sorted
  `    KEY = VALUE` lines; `-showBuildSettings -json` prints the recorded
  array-of-targets shape — one object per target carrying `action`,
  `target` and the flattened string-valued `buildSettings` map, which is
  exactly the settings oracle's resolution (`settings-oracle-capture-v1`,
  HM-39) over the full catalog for the selected tuple.
- The `-project` selector lowers the manifest the project was generated
  from (`hobereau generate`); a foreign `.xcodeproj` with no manifest or
  package refuses with the fix (`HBR-2507`), pointing at
  `hobereau import-report`.

## Runnable demo

```sh
cargo run -p hbr-cli --example xcodebuild_compat
```

The demo stands up a scratch project and the scripted fake tools, then
runs the shim end to end on Linux: `-list`, `-showBuildSettings -json`
with a `KEY=VALUE` override, a full build with the recorded markers, and
the opt-in install of the wrapper script.

## Fixture runs

Every fixture above is a pin test quoting its acceptance line verbatim:

```sh
cargo test -p hbr-xcodegen --test hm111_pins
cargo test -p hbr-cli --test hm111_pins
```
