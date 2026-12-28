# Diagnostic registry reference

Generated from the real registry (`crates/hbr-diag/registry.toml`,
parsed by `hbr_diag::registry::Registry::load`). Codes are
append-only: never renumbered or reused. `hobereau explain
HBR-xxxx` renders one entry.

### HBR-0001

- crate: `hbr-diag`
- name: `registry_invalid`
- message: diagnostic registry is invalid: {detail}
- remediation: fix crates/hbr-diag/registry.toml; entries must be unique, strictly ascending HBR-4-digit codes inside the owning crate's range

### HBR-0002

- crate: `hbr-diag`
- name: `code_invalid`
- message: diagnostic code is invalid: {detail}
- remediation: use an HBR-4-digit code that is registered in crates/hbr-diag/registry.toml

### HBR-0003

- crate: `hbr-fs`
- name: `invalid_token`
- message: path token is not repo-relative: {token}
- remediation: use paths that are relative to the worktree root with no '..' or absolute components

### HBR-0004

- crate: `hbr-fs`
- name: `stat`
- message: file metadata unavailable: {path}
- remediation: check that the input file exists and is readable

### HBR-0005

- crate: `hbr-fs`
- name: `hash`
- message: hashing failed: {path}
- remediation: check that the file is readable; report a bug if it disappears mid-hash

### HBR-0006

- crate: `hbr-fs`
- name: `atomic_write`
- message: atomic write failed: {path}
- remediation: check directory permissions and free space for the target path

### HBR-0007

- crate: `hbr-fs`
- name: `walk`
- message: sorted walk failed: {root}
- remediation: check that the directory exists and is readable

### HBR-0008

- crate: `hbr-fs`
- name: `copy`
- message: reflink copy failed: {src} -> {dst}
- remediation: the fallback copy also failed; check permissions and free space

### HBR-0009

- crate: `hbr-fs`
- name: `invalid_digest`
- message: digest is not 64 lowercase hex characters: {input}
- remediation: pass the output of Digest::to_hex or parse a 64 lowercase hex digest

### HBR-0010

- crate: `hbr-fs`
- name: `cache_corrupt`
- message: stat cache file is corrupt: {path}
- remediation: delete the file and let the next run rebuild it; the cache is a heuristic and never authoritative

### HBR-0011

- crate: `hbr-fs`
- name: `cache_version`
- message: stat cache file version unsupported: {detail}
- remediation: delete the stale cache file; versions are bumped when the on-disk format changes

### HBR-0012

- crate: `hbr-fs`
- name: `token_collision`
- message: path token collides on a case-insensitive volume: {existing} vs {new}
- remediation: rename one of the two paths so they differ beyond case; apfs and other macos volumes fold case by default

### HBR-0013

- crate: `hbr-fs`
- name: `symlink_policy`
- message: symlink is not allowed by the policy: {link}: {detail}
- remediation: remove the symlink or pick the symlink policy that matches the volume layout; links resolving outside the worktree root are never followed

### HBR-0014

- crate: `hbr-fs`
- name: `hardlink`
- message: hard link failed: {src} -> {dst}
- remediation: fall back to the copy policy for cross-device destinations; hard links stay inside one filesystem

### HBR-0015

- crate: `hbr-fs`
- name: `tree_copy`
- message: tree copy failed: {root}
- remediation: check directory permissions and free space at the copy destination

### HBR-0016

- crate: `hbr-diag`
- name: `compiler_line_unreadable`
- message: compiler output line {line_no} does not read as a known diagnostic shape: {detail}
- remediation: compare the recorded output against the classic human grammar (file:line:col: severity: message with caret, fix-it and note lines); the dashboard replays recorded captures, not live logs

### HBR-0017

- crate: `hbr-diag`
- name: `compiler_diagnostic`
- message: {message}
- remediation: read the tool's own text in the message; the recorded span, notes and fix-its render in the dashboard

### HBR-0101

- crate: `hbr-cas`
- name: `key_invalid`
- message: action key is invalid: {detail}
- remediation: build keys through hbr_cas::KeyBuilder (and the KeyRewriter for raw argv) so the format stays hbr:v1:<domain>:<blake3-hex>

### HBR-0102

- crate: `hbr-cas`
- name: `key_absolute_path`
- message: action key input contains an absolute path outside the worktree root: {path}
- remediation: rewrite absolute paths to @repo tokens through the worktree-root prefix map before keying

### HBR-0103

- crate: `hbr-cas`
- name: `write`
- message: CAS write failed: {path}
- remediation: check cache directory permissions and free space for the CAS blob path

### HBR-0104

- crate: `hbr-cas`
- name: `read`
- message: CAS read failed: {path}
- remediation: check cache directory permissions; rebuild the action to regenerate the blob

### HBR-0105

- crate: `hbr-cas`
- name: `content_mismatch`
- message: CAS content mismatch: {key}
- remediation: the cache blob for this key holds different bytes; run hobereau clean and rebuild

### HBR-0106

- crate: `hbr-cas`
- name: `metadata`
- message: CAS metadata unavailable: {path}
- remediation: metadata is observational; rebuild the action or re-put the blob to regenerate it

### HBR-0107

- crate: `hbr-cas`
- name: `gc`
- message: CAS garbage collection failed: {path}
- remediation: check cache directory permissions; run hobereau clean if the sweep stays broken

### HBR-0108

- crate: `hbr-cas`
- name: `clone_out`
- message: CAS clone-out failed: {key} -> {dst}
- remediation: check the destination directory permissions and free space

### HBR-0109

- crate: `hbr-cas`
- name: `verify_mismatch`
- message: CAS blob failed verification and was quarantined: {digest}
- remediation: rebuild the action or re-put the content to regenerate the blob; the quarantined copy is kept under the CAS quarantine directory for inspection

### HBR-0110

- crate: `hbr-cas`
- name: `manifest_invalid`
- message: action cache manifest is invalid: {path}
- remediation: rebuild the action so the manifest is regenerated; manifests are observational caches keyed by the action key

### HBR-0111

- crate: `hbr-cas`
- name: `replay`
- message: CAS manifest replay failed: {path}
- remediation: check destination directory permissions and free space; ensure every manifest entry is in the store before replaying

### HBR-0201

- crate: `hbr-graph`
- name: `invalid`
- message: action graph is invalid: {detail}
- remediation: check for duplicate action ids and references to actions that were never added

### HBR-0202

- crate: `hbr-graph`
- name: `cycle`
- message: action graph has a dependency cycle: {cycle}
- remediation: break the cycle between the listed actions; the scheduler requires a DAG

### HBR-0203

- crate: `hbr-graph`
- name: `journal_write`
- message: journal write failed: {path}
- remediation: check cache directory permissions and free space for the journals directory

### HBR-0204

- crate: `hbr-graph`
- name: `action_panicked`
- message: action panicked: {action_id}
- remediation: the action implementation panicked; fix the bug reported in the detail context

### HBR-0205

- crate: `hbr-graph`
- name: `output_conflict`
- message: two actions declare the same output: {detail}
- remediation: give every declared output a unique path; a shared artifact must be produced by one action and consumed through an output-slot input

### HBR-0206

- crate: `hbr-graph`
- name: `jobserver_io`
- message: jobserver token pipe failed: {detail}
- remediation: check the scratch directory permissions and free space; the scheduler falls back to its own jobs bound without a jobserver

### HBR-0207

- crate: `hbr-graph`
- name: `scratch_io`
- message: scratch directory io failed: {detail}
- remediation: check cache directory permissions and free space for the build scratch root

### HBR-0208

- crate: `hbr-graph`
- name: `depfile_invalid`
- message: depfile is invalid: {detail}
- remediation: check the tool's -MF output; a depfile must be make-syntax with one or more `target: prerequisite` rules, and an action that declares a depfile must write it on every successful run

### HBR-0209

- crate: `hbr-graph`
- name: `depfile_path_unkeyable`
- message: depfile path is not keyable: {path}
- remediation: keep dependencies inside the worktree, SDK and toolchain roots, and configure the SDK and toolchain roots so absolute dependency paths can be keyed

### HBR-0210

- crate: `hbr-graph`
- name: `manifest_io`
- message: discovered-input manifest io failed: {detail}
- remediation: check cache directory permissions and free space; discovered-input manifests are observational caches and never invalidate a run

### HBR-0211

- crate: `hbr-graph`
- name: `state_invalid`
- message: action-record state is invalid and was discarded: {detail}
- remediation: rely on the rebuild: the discarded state was never trusted, the build continues from the cache and the records are rewritten at the end of the run; if this repeats, check the state file's writer

### HBR-0212

- crate: `hbr-graph`
- name: `state_io`
- message: action-record state io failed: {detail}
- remediation: check the state directory permissions and free space; stale state only costs rebuild reasons, never correctness

### HBR-0213

- crate: `hbr-graph`
- name: `resource_overweight`
- message: action weight exceeds the resource pool: {detail}
- remediation: raise the pool's cpu slots or memory budget, or lower the action's declared weight; the scheduler refuses to start a build it could not finish

### HBR-0214

- crate: `hbr-graph`
- name: `sim_fault_injected`
- message: chaos fault injected: {detail}
- remediation: this fault is the chaos executor's injected fault, not a real build failure; re-run without --chaos to build normally

### HBR-0215

- crate: `hbr-graph`
- name: `sim_invariant_violated`
- message: chaos invariant violated: {detail}
- remediation: a faulted build diverged from the serial reference; replay the logged seed with the minimizer to shrink the failing schedule, then fix the bug it isolates

### HBR-0216

- crate: `hbr-graph`
- name: `sim_replay_mismatch`
- message: chaos seed does not replay: {detail}
- remediation: the minimized schedule must reproduce the same violations deterministically; re-run the minimizer and check the harness for real nondeterminism

### HBR-0217

- crate: `hbr-graph`
- name: `sim_schedule_invalid`
- message: chaos schedule is invalid: {detail}
- remediation: fault targets must name actions of the graph the session runs; derive schedules with ChaosSchedule::seeded instead of hand-writing targets

### HBR-0301

- crate: `hbr-fixtures`
- name: `no_scripted_response`
- message: fake driver has no scripted response for argv: {argv}
- remediation: add a scripted step whose argv pattern prefixes this invocation; the detail context carries the argv diff

### HBR-0302

- crate: `hbr-fixtures`
- name: `input_invalid`
- message: fixture builder input is invalid: {detail}
- remediation: fix the fixture builder arguments; builders are deterministic and never fall back silently

### HBR-0303

- crate: `hbr-fixtures`
- name: `golden_mismatch`
- message: golden mismatch: {path}
- remediation: re-run with HBR_UPDATE_GOLDENS=1 to refresh the golden file if the new render is intentional

### HBR-0304

- crate: `hbr-fixtures`
- name: `golden_io`
- message: golden harness I/O failed: {path}
- remediation: check that the golden directory exists and is writable

### HBR-0305

- crate: `hbr-toolchain`
- name: `probe`
- message: toolchain probe failed: {detail}
- remediation: set DEVELOPER_DIR to an existing Xcode/CLT directory or install the Command Line Tools

### HBR-0306

- crate: `hbr-toolchain`
- name: `tool_unavailable`
- message: required tool is unavailable: {tool}
- remediation: check that the tool exists under the active toolchain's usr/bin; run hobereau doctor for the per-check report

### HBR-0307

- crate: `hbr-toolchain`
- name: `sdk_not_found`
- message: macOS SDK not found under {root}
- remediation: install a MacOSX SDK under <developer_dir>/Platforms/MacOSX.platform/Developer/SDKs or point DEVELOPER_DIR at a full Xcode

### HBR-0308

- crate: `hbr-toolchain`
- name: `fingerprint`
- message: toolchain fingerprint failed: {path}
- remediation: check that the toolchain and SDK contents are readable; fingerprints hash every file

### HBR-0309

- crate: `hbr-toolchain`
- name: `sdk_settings_invalid`
- message: SDK settings are missing or invalid: {root}
- remediation: reinstall the platform SDK or ship an SDKSettings.json next to the SDK root

### HBR-0310

- crate: `hbr-toolchain`
- name: `license_not_accepted`
- message: the Xcode license is not accepted: {detail}
- remediation: accept the Xcode license with xcodebuild -license accept, then rerun hobereau doctor

### HBR-0311

- crate: `hbr-toolchain`
- name: `first_launch_incomplete`
- message: first-launch components are not installed: {detail}
- remediation: install the platform components with xcodebuild -runFirstLaunch

### HBR-0312

- crate: `hbr-toolchain`
- name: `disk_space_low`
- message: free disk space {free} is below the required {required}
- remediation: free space on the volume that holds the cache dir or point HBR_CACHE_DIR at a volume with enough room

### HBR-0313

- crate: `hbr-toolchain`
- name: `cache_dir_unwritable`
- message: cache dir is not writable: {path}
- remediation: create the cache directory or point HBR_CACHE_DIR at a writable location

### HBR-0314

- crate: `hbr-toolchain`
- name: `sdk_unresolved`
- message: SDKROOT=auto resolved no SDK for {platform} under {developer_dir}
- remediation: install the platform's SDK (Xcode carries every Apple platform) or pin the SDK root explicitly instead of SDKROOT=auto

### HBR-0315

- crate: `hbr-toolchain`
- name: `metal_toolchain_missing`
- message: the Metal toolchain component is not installed: {detail}
- remediation: install the Metal toolchain component with xcodebuild -downloadComponent metalToolchain (Xcode Settings > Components installs the same package), then rerun hobereau doctor

### HBR-0316

- crate: `hbr-toolchain`
- name: `keychain_cli_missing`
- message: the macOS security CLI is unavailable: {detail}
- remediation: use file or env credential sources on this host (the file source enforces mode 0600); keychain sources resolve only where the macOS security CLI is present, then rerun hobereau doctor

### HBR-0317

- crate: `hbr-toolchain`
- name: `linux_sdk_pair_unsupported`
- message: the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}
- remediation: consult ADR-0031's supported (Swift, SDK) matrix: upgrade the Linux toolchain or supply the SDK version the pair row names, then rerun hobereau doctor

### HBR-0318

- crate: `hbr-toolchain`
- name: `linux_sdk_lane_incomplete`
- message: the Linux host lane is incomplete: {detail}
- remediation: install the missing tool (swift, clang, lld or pgr) or import an SDK archive with `hobereau sdk import`, then rerun hobereau doctor; the lane never guesses a version it cannot read

### HBR-0319

- crate: `hbr-toolchain`
- name: `xcode_version_outside_range`
- message: the Xcode version is outside the validated range: {detail}
- remediation: select a validated Xcode with DEVELOPER_DIR or xcode-select (support policy N and N-1), or review the canary drift report for the behaviors the version excludes, then rerun hobereau doctor

### HBR-0401

- crate: `hbr-model`
- name: `manifest_invalid`
- message: manifest is invalid: {detail}
- remediation: fix hobereau.toml per docs/ARCHITECTURE.md §7; [project] requires name, platforms and min_os

### HBR-0402

- crate: `hbr-model`
- name: `settings_expansion`
- message: settings expansion failed: {detail}
- remediation: use $(VAR) or $(VAR:identifier) referencing a variable defined on the settings stack; unsupported modifiers fail closed

### HBR-0403

- crate: `hbr-model`
- name: `product_type_unknown`
- message: unknown product type: {detail}
- remediation: use one of Application, Framework, StaticLib, DynamicLib, Bundle, AppExtension, TestBundle (§5.6); unknown product types fail closed

### HBR-0404

- crate: `hbr-model`
- name: `platform_unknown`
- message: unknown platform: {detail}
- remediation: phase 1 targets macOS only (docs/ARCHITECTURE.md §1 non-goals)

### HBR-0405

- crate: `hbr-pbxproj`
- name: `parse`
- message: OpenStep parse error: {detail}
- remediation: check quotes, dictionary separators and array commas around the reported span

### HBR-0406

- crate: `hbr-pbxproj`
- name: `document_invalid`
- message: pbxproj document is invalid: {detail}
- remediation: the document must be the // !$*UTF8*$! prologue followed by a root dictionary carrying archiveVersion and objects

### HBR-0407

- crate: `hbr-pbxproj`
- name: `object_invalid`
- message: pbxproj object is invalid: {detail}
- remediation: objects referenced by the target graph must carry an isa and the fields the importer consumes

### HBR-0408

- crate: `hbr-pbxproj`
- name: `product_type_unsupported`
- message: unsupported product type: {detail}
- remediation: map the productType to a §5.6 product or reject the target; unknown product types fail closed, never silently skip

### HBR-0409

- crate: `hbr-model`
- name: `dependency_cycle`
- message: target dependency cycle: {path}
- remediation: break the cycle between the named targets; the message carries the path

### HBR-0410

- crate: `hbr-model`
- name: `duplicate_name`
- message: duplicate name: {detail}
- remediation: rename one of the duplicated projects or targets; names are unique per workspace (projects) and per project (targets)

### HBR-0411

- crate: `hbr-model`
- name: `sources_missing`
- message: target has no sources: {target}
- remediation: add source files to the target or remove it; aggregate-only targets arrive with their own milestones

### HBR-0412

- crate: `hbr-model`
- name: `dependency_unknown`
- message: unknown target dependency: {target} depends on {dependency}
- remediation: add the named target to the project or change the dependency kind; only target-kind edges resolve locally

### HBR-0413

- crate: `hbr-model`
- name: `settings_modifier_unknown`
- message: unknown settings modifier: {detail}
- remediation: use one of the documented modifiers: identifier, c99extidentifier, rfc1034identifier, lower, upper, base, dir, file, suffix, standardizepath, quote or default=value; unknown modifiers fail closed

### HBR-0414

- crate: `hbr-model`
- name: `settings_cycle`
- message: settings expansion cycle: {path}
- remediation: break the self-referencing setting; the message names the cycle path and $(inherited) pulls the lower-layer value explicitly

### HBR-0415

- crate: `hbr-model`
- name: `settings_condition_invalid`
- message: conditional setting is invalid: {detail}
- remediation: write conditions as key[sdk=pattern][arch=pattern] with fnmatch-style patterns; only the sdk and arch parameters are supported until the platform model widens with HM-66

### HBR-0416

- crate: `hbr-model`
- name: `config_unknown_key`
- message: unknown config key: {detail}
- remediation: compare the key against the generated JSON schema and the A.11 layer table; fix or remove the key

### HBR-0417

- crate: `hbr-model`
- name: `config_invalid_value`
- message: config value is invalid: {detail}
- remediation: fix the value type or content per the schema (booleans are true/false, jobs is a non-negative integer); reserved tables stay empty until their milestone lands

### HBR-0418

- crate: `hbr-model`
- name: `config_schema_version_unsupported`
- message: config schema version is unsupported: {detail}
- remediation: pin schema_version = 1 or upgrade hobereau; the migration framework reports the current version and its steps

### HBR-0419

- crate: `hbr-model`
- name: `script_untrusted`
- message: script is not trusted: {detail}
- remediation: remove the script phase or build rule, or wait for the trust model (HM-52): scripts execute only after a recorded trust decision clears them

### HBR-0420

- crate: `hbr-pbxproj`
- name: `legacy_target_rejected`
- message: legacy target rejected: {detail}
- remediation: rebuild the target as a native or aggregate target inside the hermetic model; external build tools need the trust model (HM-52) and stay rejected until then

### HBR-0421

- crate: `hbr-pbxproj`
- name: `source_tree_unresolvable`
- message: sourceTree is unresolvable: {detail}
- remediation: write one of the documented sourceTree kinds ("", "<group>", SOURCE_ROOT, BUILT_PRODUCTS_DIR, SDKROOT, DEVELOPER_DIR, "<absolute>") with a path inside its root; unknown kinds fail closed, never silently skip

### HBR-0422

- crate: `hbr-pbxproj`
- name: `package_requirement_invalid`
- message: package requirement is invalid: {detail}
- remediation: write one of the documented requirement kinds (exactVersion, range, branch, upToNextMajorVersion, upToNextMinorVersion, minimumVersion) with the matching version field; unknown kinds fail closed

### HBR-0423

- crate: `hbr-pbxproj`
- name: `container_proxy_unresolvable`
- message: container proxy is unresolvable: {detail}
- remediation: a cross-project dependency needs a PBXContainerItemProxy whose containerPortal names the other project's file reference in this document and whose remoteGlobalIDString and remoteInfo are set

### HBR-0424

- crate: `hbr-pbxproj`
- name: `filesystem_lowering_unavailable`
- message: filesystem-backed lowering failed: {detail}
- remediation: synchronized folders and xcconfig base configurations are disk-backed: lower with a project root (import_project) and make sure the referenced paths are readable and inside the root

### HBR-0425

- crate: `hbr-pbxproj`
- name: `object_version_unmapped`
- message: objectVersion is unmapped: {detail}
- remediation: the document's objectVersion must sit in the mapped 46-77 matrix (ADR-0017); re-open the project in a supported Xcode or pin the version the toolchain wrote

### HBR-0426

- crate: `hbr-pbxproj`
- name: `copy_destination_unknown`
- message: copy-files destination is unknown: {detail}
- remediation: write one of the mapped dstSubfolderSpec integers (0, 1, 6, 7, 10, 11, 12, 13, 15, 16); unknown destination specs fail closed, never silently skip

### HBR-0427

- crate: `hbr-pbxproj`
- name: `link_flag_refused`
- message: linker flag is refused: {detail}
- remediation: use one of the mapped OTHER_LDFLAGS tokens (-l<name>, -framework, -weak_framework, -weak_library, -rpath); the wider settings-to-flags catalog arrives with HM-45, unmapped tokens fail closed naming the token

### HBR-0428

- crate: `hbr-pbxproj`
- name: `phase_unsupported`
- message: build phase is unsupported: {detail}
- remediation: write one of the lowered phase isas (PBXSourcesBuildPhase, PBXHeadersBuildPhase, PBXFrameworksBuildPhase, PBXResourcesBuildPhase, PBXCopyFilesBuildPhase, PBXShellScriptBuildPhase); exotic phases fail closed naming the isa

### HBR-0429

- crate: `hbr-pbxproj`
- name: `scheme_entry_unknown`
- message: scheme entry is unknown: {detail}
- remediation: name an existing target in the scheme's BuildActionEntry (the BlueprintName resolves against the project's targets); unknown entries fail closed, never silently skip

### HBR-0430

- crate: `hbr-pbxproj`
- name: `scheme_order_cycle`
- message: scheme build order cycle: {detail}
- remediation: break the dependency cycle between the named targets; Workspace::validate reports the same cycle with its full path

### HBR-0431

- crate: `hbr-pbxproj`
- name: `workspace_document_invalid`
- message: workspace document is invalid: {detail}
- remediation: contents.xcworkspacedata is a Workspace-rooted XML document whose children are FileRef and Group elements; malformed XML and unknown elements fail closed

### HBR-0432

- crate: `hbr-pbxproj`
- name: `workspace_location_unresolvable`
- message: workspace location is unresolvable: {detail}
- remediation: write one of the mapped location prefixes (group:, container:, absolute:, self:) with a path inside its root; unknown prefixes and escapes fail closed, never silently skip

### HBR-0433

- crate: `hbr-pbxproj`
- name: `scheme_document_invalid`
- message: scheme document is invalid: {detail}
- remediation: an .xcscheme document is Scheme-rooted XML carrying at least a BuildAction; malformed XML and missing build actions fail closed

### HBR-0434

- crate: `hbr-pbxproj`
- name: `scheme_object_invalid`
- message: scheme object is invalid: {detail}
- remediation: every BuildActionEntry and TestableReference carries a full BuildableReference (BlueprintIdentifier, BuildableName, BlueprintName, ReferencedContainer) and every buildFor* attribute is YES or NO

### HBR-0435

- crate: `hbr-pbxproj`
- name: `destination_key_unknown`
- message: destination key is unknown: {detail}
- remediation: use one of the mapped -destination keys (platform, variant, arch, device, name, id, OS) or the generic/platform=<platform> form; unknown keys fail closed naming the key

### HBR-0436

- crate: `hbr-pbxproj`
- name: `destination_value_invalid`
- message: destination value is invalid: {detail}
- remediation: write comma-separated key=value pairs with non-empty values and no duplicate keys; the generic/platform form rides alone

### HBR-0501

- crate: `hbr-swiftpm`
- name: `manifest_unreadable`
- message: Package.swift could not be read: {detail}
- remediation: check that Package.swift exists at the package root and is readable

### HBR-0502

- crate: `hbr-swiftpm`
- name: `dependency_unpinned`
- message: unpinned remote dependency: {detail}
- remediation: pin the dependency in Package.resolved (swift package resolve); phase 1 fails closed on unpinned remote dependencies

### HBR-0503

- crate: `hbr-swiftpm`
- name: `resolved_invalid`
- message: Package.resolved is invalid: {detail}
- remediation: regenerate Package.resolved with swift package resolve; the file must be the v1 object.pins or v2 pins JSON schema

### HBR-0504

- crate: `hbr-swiftpm`
- name: `dump_failed`
- message: dump-package failed: {detail}
- remediation: the dump-package subprocess reported failure; check the manifest for syntax errors and that swift is on the scrubbed PATH

### HBR-0505

- crate: `hbr-swiftpm`
- name: `dump_output_invalid`
- message: dump-package output is invalid: {detail}
- remediation: the dump-package JSON does not match the documented schema; regenerate it with a current swift toolchain

### HBR-0506

- crate: `hbr-swiftpm`
- name: `target_graph_invalid`
- message: package target graph is invalid: {detail}
- remediation: check for duplicate target names and dependencies that reference undeclared targets or products

### HBR-0507

- crate: `hbr-swiftpm`
- name: `manifest_outside_subset`
- message: Package.swift is outside the declarative subset: {construct} at {span}: {detail}
- remediation: move the manifest inside the declarative subset or let the dump-package fallback take over; the fallback needs a swift toolchain and runs hermetically

### HBR-0508

- crate: `hbr-swiftpm`
- name: `resolve_dependency_unpinned`
- message: dependency is not pinned: {detail}
- remediation: run `hobereau resolve` to record pins in Package.resolved; phase 1 fails closed on unpinned remote dependencies and does not version-solve (HM-51)

### HBR-0509

- crate: `hbr-swiftpm`
- name: `registry_pin_unsupported`
- message: registry-backed pin is unsupported: {detail}
- remediation: pin the dependency from its source-control URL; registry-backed pins arrive with version resolution (HM-51)

### HBR-0510

- crate: `hbr-swiftpm`
- name: `fetch_failed`
- message: dependency fetch failed: {detail}
- remediation: check that git is on the scrubbed PATH and the URL is reachable; fetch is the only network I/O and runs through ToolDriver with a scrubbed environment

### HBR-0511

- crate: `hbr-swiftpm`
- name: `checkout_revision_mismatch`
- message: checkout revision does not match the pin: {detail}
- remediation: the checkout must equal the pinned revision; refresh Package.resolved with swift package resolve and clear the fetch ledger

### HBR-0512

- crate: `hbr-swiftpm`
- name: `origin_hash_mismatch`
- message: Package.resolved origin hash does not match the manifest: {detail}
- remediation: the manifest dependency set changed since the lockfile was written; re-resolve to refresh Package.resolved and its origin hash

### HBR-0513

- crate: `hbr-swiftpm`
- name: `source_discovery_failed`
- message: source discovery failed: {detail}
- remediation: check that the target's sources sit under the declared path or a predefined root (Sources, Source, src, srcs; Tests for test targets); mixed-language targets are fenced until HM-43

### HBR-0514

- crate: `hbr-swiftpm`
- name: `tools_version_gate`
- message: settings member is newer than the declared tools version: {detail}
- remediation: raise the swift-tools-version header to the member's minimum or drop the setting; a newer feature never silently applies

### HBR-0515

- crate: `hbr-swiftpm`
- name: `settings_member_unsupported`
- message: settings member is outside the phase-1 mapping: {detail}
- remediation: move the manifest to the dump-package fallback or drop the member; unsupported members fail closed instead of being dropped

### HBR-0516

- crate: `hbr-swiftpm`
- name: `resource_rule_duplicate`
- message: duplicate resource rule: {detail}
- remediation: declare each file under exactly one resource rule; nested declarations inside an already-declared directory are duplicates

### HBR-0517

- crate: `hbr-swiftpm`
- name: `binary_checksum_mismatch`
- message: binary target checksum mismatch: {detail}
- remediation: verify the artifact source is the one the declared checksum names and re-download; the mismatched archive is refused instead of extracted

### HBR-0518

- crate: `hbr-swiftpm`
- name: `binary_artifact_invalid`
- message: binary target artifact is invalid: {detail}
- remediation: declare a checksum of 64 hexadecimal SHA-256 characters, point path: at an existing .xcframework directory, or re-export and re-upload the archive

### HBR-0519

- crate: `hbr-swiftpm`
- name: `xcframework_plist_invalid`
- message: XCFramework Info.plist is invalid: {detail}
- remediation: the Info.plist must be the XML plist with an AvailableLibraries array of library dicts; re-export the framework

### HBR-0520

- crate: `hbr-swiftpm`
- name: `xcframework_slice_missing`
- message: no XCFramework slice matches the destination: {detail}
- remediation: check the destination's platform, arch and variant against the framework's AvailableLibraries; re-export with the missing slice

### HBR-0521

- crate: `hbr-swiftpm`
- name: `trait_decl_invalid`
- message: package traits declaration is invalid: {detail}
- remediation: declare each trait once, keep requested and enabledTraits names declared, and reserve the default and defaults names for the .default member

### HBR-0522

- crate: `hbr-swiftpm`
- name: `trait_cycle`
- message: package trait graph has a cycle: {detail}
- remediation: break the enabledTraits cycle named in the detail; traits compose acyclically

### HBR-0523

- crate: `hbr-swiftpm`
- name: `resolution_conflict`
- message: version resolution found a conflict: {detail}
- remediation: raise or align the requirements the derivation names so one version satisfies every dependent, or pin the graph in Package.resolved; the derivation chain names each conflicting requirement and its requirer

### HBR-0524

- crate: `hbr-swiftpm`
- name: `resolve_requirement_invalid`
- message: version requirement is invalid: {detail}
- remediation: declare the requirement as from:, upToNextMinor, exact, range, branch or revision; a dumped requirement must carry a known kind key and the manifest must stay inside the declarative subset

### HBR-0525

- crate: `hbr-swiftpm`
- name: `resolve_config_invalid`
- message: resolve configuration is invalid: {detail}
- remediation: check the mirrors.json schema version and the netrc block structure; both parse fail-closed and an unusable file is refused instead of ignored

### HBR-0526

- crate: `hbr-swiftpm`
- name: `plugin_api_unsupported`
- message: plugin API version {version} is unsupported: this build speaks versions 1..={max}
- remediation: rebuild the plugin against the plugin API version this runner supports, or pin the plugin to a release that speaks it; the diagnostic names the version the plugin required

### HBR-0527

- crate: `hbr-swiftpm`
- name: `plugin_output_invalid`
- message: plugin output does not match the protocol schema: {detail}
- remediation: check the plugin emits a well-formed PluginOutput document on stdout; the protocol schema is versioned and every field is required

### HBR-0528

- crate: `hbr-swiftpm`
- name: `plugin_run_failed`
- message: plugin {plugin} failed with exit {exit}: {detail}
- remediation: run the plugin outside the build to see its full output; a plugin that refuses the declared sandbox surface is reported as the trust model's violation diagnostic instead

### HBR-0529

- crate: `hbr-swiftpm`
- name: `binary_artifact_layout_unsupported`
- message: binary artifact layout is unsupported: {detail}
- remediation: archive the binary target as a zip with one .xcframework directory at its root; an artifact bundle is not consumed by the phase-1 binary lane

### HBR-0601

- crate: `hbr-compile`
- name: `input_unreadable`
- message: compile input could not be read: {path}
- remediation: check that the source or header file exists and is readable; digests come from the StatCache at plan time

### HBR-0602

- crate: `hbr-compile`
- name: `depfile_invalid`
- message: dependency file is invalid: {detail}
- remediation: the tool's -MD -MF output must be a GCC-style .d rule; rebuild the action to regenerate it

### HBR-0603

- crate: `hbr-compile`
- name: `dep_outside_root`
- message: dependency path is outside the worktree root: {path}
- remediation: compile with repo-relative or root-internal absolute paths; dependencies outside the worktree root cannot become @repo tokens (§5.1)

### HBR-0604

- crate: `hbr-compile`
- name: `scan_output_invalid`
- message: scan-dependencies output is invalid: {detail}
- remediation: the swift-frontend -frontend -scan-dependencies JSON must carry a modules array with name, sourceFiles and dependsOn; regenerate it with a current swift toolchain

### HBR-0605

- crate: `hbr-compile`
- name: `scan_cycle`
- message: module scan graph has a dependency cycle: {cycle}
- remediation: break the module cycle reported in the detail context; the explicit-module build requires a DAG (HM-09 A2)

### HBR-0606

- crate: `hbr-compile`
- name: `tool_failed`
- message: compile tool invocation failed: {detail}
- remediation: check the captured stderr and the compile argv; the tool must exit 0 for the action to produce output

### HBR-0607

- crate: `hbr-compile`
- name: `output_unreadable`
- message: compile output is missing or unreadable: {path}
- remediation: the compile argv must -o the declared output path; check the tool script and the output-file-map layout

### HBR-0608

- crate: `hbr-compile`
- name: `key_unbuildable`
- message: compile action key could not be built: {detail}
- remediation: build keys through hbr_cas::KeyInput; absolute paths outside the worktree root cannot be keyed (§5.2)

### HBR-0609

- crate: `hbr-compile`
- name: `source_type_unsupported`
- message: source file type is unsupported: {path}
- remediation: phase 1 compiles .swift via swiftc and .c/.cc/.cpp/.m/.mm via clang; other file types are rejected with this diagnostic, never silently skipped (§1 non-goals)

### HBR-0610

- crate: `hbr-compile`
- name: `setting_unresolved`
- message: build setting failed to expand: {setting}
- remediation: fix the macro reference in the setting; the settings stack must expand before argv synthesis (HM-19)

### HBR-0611

- crate: `hbr-compile`
- name: `tool_diagnostic`
- message: the compile tool emitted a diagnostic: {detail}
- remediation: fix the source location the diagnostic labels; the message is parsed from the tool's stderr with its file:line:column span

### HBR-0612

- crate: `hbr-compile`
- name: `swift_setting_invalid`
- message: swift build setting carries an unknown value: {setting}={value}
- remediation: set the swift setting to a documented value (swift-version 4/4.2/5/6; strict-concurrency minimal/targeted/complete; optimization -Onone/-O/-Osize/-Ounchecked; compilation mode wholemodule/incremental/singlefile) — unknown values are rejected, never silently skipped (§1 non-goals; HM-25)

### HBR-0613

- crate: `hbr-compile`
- name: `module_product_invalid`
- message: module product bundle is invalid: {detail}
- remediation: the CAS payload of a module compile is the encoding v1 bundle (entry count, then sorted path/content pairs); re-run the action to regenerate it and investigate the cache for poisoning (HM-25)

### HBR-0614

- crate: `hbr-compile`
- name: `module_builder_kind_unsupported`
- message: the swift-only module builder met a non-swift module: {detail}
- remediation: build mixed swift/clang module graphs with module_actions (HM-42); the swift-only surface builds swift modules only

### HBR-0615

- crate: `hbr-compile`
- name: `scan_kind_unknown`
- message: scan-dependencies module kind is unknown: {detail}
- remediation: the accepted module kinds are swift, swiftPrebuiltExternal, clang, swiftPlaceholder and swiftSource (HM-42); regenerate the scan with a current swift toolchain

### HBR-0616

- crate: `hbr-compile`
- name: `module_definition_conflict`
- message: two targets define module differently: {detail}
- remediation: rename one target's module or make the scanned sources agree; the module table builds one action per module name (HM-42)

### HBR-0617

- crate: `hbr-compile`
- name: `pcm_command_line_missing`
- message: clang module scan entry carries no command line: {detail}
- remediation: the PCM build replays the scanner-recorded command line (details.clang.commandLine); regenerate the scan with a current swift toolchain (HM-42)

### HBR-0618

- crate: `hbr-compile`
- name: `sdk_external_unresolved`
- message: sdk external module is unresolved: {detail}
- remediation: probe the SDK with hbr-toolchain and pass it in the compile config, or regenerate the scan with a current swift toolchain (HM-42); a path covered by neither the worktree root nor the probed SDK root refuses the run

### HBR-0619

- crate: `hbr-compile`
- name: `mixed_target_invalid`
- message: mixed target cannot be planned: {detail}
- remediation: make the target's mixed-language nouns agree (a bridging header needs swift sources; framework headers need declared headers) or drop the noun the target cannot carry (HM-43)

### HBR-0620

- crate: `hbr-compile`
- name: `setting_value_invalid`
- message: build setting carries an unknown value: {setting}={value}
- remediation: use one of the setting's documented values; the flags table maps exactly the xcode-documented set and verbatim unknown flags ride other_cflags / other_swift_flags (HM-45)

### HBR-0621

- crate: `hbr-compile`
- name: `setting_not_supported`
- message: build setting affects compilation but has no mapping: {setting}
- remediation: move the setting's flags into other_cflags / other_swift_flags, or drop it; the flags table maps settings per the xcode oracle and never guesses (HM-45)

### HBR-0622

- crate: `hbr-compile`
- name: `lto_backend_unsupported`
- message: LTO is not supported by the {backend} backend: {detail}
- remediation: set link.backend = "ld64" to link with LTO, or disable llvm_lto; peregrine rejects LTO today and hobereau never patches peregrine (HM-45, ADR-0013)

### HBR-0623

- crate: `hbr-compile`
- name: `sanitizer_runtime_unresolved`
- message: sanitizer runtime library is unresolved: {detail}
- remediation: probe a toolchain whose clang resource dir carries the sanitizer runtime (usr/lib/clang/<ver>/lib/darwin); a product without its runtime crashes at load, so the plan refuses (HM-45)

### HBR-0624

- crate: `hbr-compile`
- name: `swift_incremental_primary_files_unsupported`
- message: compile.swift.incremental = primary-files is unsupported: {detail}
- remediation: set compile.swift.incremental = "driver" — the delegate mode plans -incremental with a hermetic state dir and captures the per-file state to the cas; adr-0020 (spike s11) closed primary-file orchestration because the swiftdeps container is fragile and opaque and swift-driver owns the cascade (HM-46)

### HBR-0625

- crate: `hbr-compile`
- name: `swift_incremental_state_unreadable`
- message: prior swiftdeps state is unreadable: {detail}
- remediation: clear the module's build directory to start a clean incremental state; the plan falls back to a full module rebuild and journals the reason (HM-46, ADR-0020)

### HBR-0626

- crate: `hbr-compile`
- name: `swift_incremental_wmo_conflict`
- message: incremental builds do not mix with whole-module builds: {detail}
- remediation: keep compile.swift.incremental = "driver" for non-whole-module compilation modes, or drop the setting for the whole-module job; the plan rebuilds the module whole and journals the reason (HM-46, ADR-0020)

### HBR-0627

- crate: `hbr-compile`
- name: `swift_incremental_mode_unknown`
- message: compile.swift.incremental carries an unknown value: {detail}
- remediation: set compile.swift.incremental to one of driver | primary-files; primary-files is refused per adr-0020, driver is the shipped delegate mode (HM-46)

### HBR-0628

- crate: `hbr-compile`
- name: `profile_unknown`
- message: build profile is unknown: {value}
- remediation: use one of the documented profiles (default, dev-loop); the --profile value drives the settings stack's cli layer (HM-60 A2)

### HBR-0629

- crate: `hbr-compile`
- name: `compile_cache_unavailable`
- message: compiler compile caching is unavailable: {reason}
- remediation: the capability probe refused caching (the toolchain lacks the cache-compile-job flags or explicit modules are off); the normal disable path is a journaled fallback, this surfaces only when caching is required (HM-61 A1)

### HBR-0630

- crate: `hbr-compile`
- name: `compile_cache_remark_invalid`
- message: a cache-compile-job remark is malformed: {detail}
- remediation: the -Rcache-compile-job remark stream must carry a DebugLoc File on every cache-compile-job record; hobereau never silently drops a per-file hit or miss (HM-61 A3)

### HBR-0631

- crate: `hbr-compile`
- name: `compile_cache_output_io`
- message: the compile-cache output store failed: {detail}
- remediation: the cache write/read seam plumbed through the action (HM-61 A2) reads and writes one file per compile-cache key under <cas_path>/outputs/<key> through the real atomic-write seam; a non-hex key or an IO failure fails closed rather than trusting a poisoned or unreadable cached output

### HBR-0632

- crate: `hbr-compile`
- name: `backdeploy_target_invalid`
- message: the back-deployment consult is invalid: {detail}
- remediation: the deployment target must be a dotted numeric version (the Xcode spelling, e.g. "14.0"); the Swift back-deployment library table refuses unparsable targets instead of guessing which libraries the OS ships (HM-67)

### HBR-0633

- crate: `hbr-compile`
- name: `docc_unavailable`
- message: the docc toolchain is unavailable: {detail}
- remediation: doc build and doc preview run the real `docc` binary through the process seam and refuse typed on a host that does not ship it; install Xcode or a standalone docc toolchain, or inspect the planned argv without executing it through the plan surface (HM-114)

### HBR-0634

- crate: `hbr-compile`
- name: `docc_catalog_invalid`
- message: the .docc catalog is invalid: {detail}
- remediation: a documentation catalog is a directory named *.docc carrying an Info.plist with CFBundleIdentifier and CFBundleName; restore the missing Info.plist or point the target at the catalog that has one (HM-114)

### HBR-0635

- crate: `hbr-compile`
- name: `docc_catalog_ambiguous`
- message: the target declares more than one .docc catalog: {detail}
- remediation: one target documents exactly one catalog; remove the extra .docc directory from the target's source roots or split the target (HM-114)

### HBR-0636

- crate: `hbr-compile`
- name: `hosting_base_path_invalid`
- message: the static hosting base path is invalid: {detail}
- remediation: a hosting base path is a rooted URL prefix: it starts with a single slash, carries no .. segment, no protocol-relative double slash and no trailing slash (e.g. /docs); fix the --base-path value (HM-114)

### HBR-0637

- crate: `hbr-compile`
- name: `docc_output_missing`
- message: the docc output is missing or unreadable: {detail}
- remediation: every documentation action reads its declared output back into the content store after the tool exits zero; a missing symbol graph or convert output fails closed instead of caching an empty payload — rerun the build and inspect the tool's stderr for the underlying failure (HM-114)

### HBR-0638

- crate: `hbr-compile`
- name: `symbol_graph_sources_empty`
- message: the target has no sources to extract a symbol graph from: {detail}
- remediation: symbol-graph-only documentation needs at least one compilable source; add sources to the target or drop the docs request for it (HM-114)

### HBR-0701

- crate: `hbr-link`
- name: `request_invalid`
- message: link request is invalid: {detail}
- remediation: the request needs at least one object/archive input and a non-empty output path; check the graph builder that assembled it

### HBR-0702

- crate: `hbr-link`
- name: `flag_unknown`
- message: unknown linker flag: {flag}
- remediation: use a flag from hbr-link's known-flag table or extend the table with a typed entry; unknown flags are refused with this fix, never silently dropped (§5.5, HM-10 A4)

### HBR-0703

- crate: `hbr-link`
- name: `probe_failed`
- message: linker probe failed: {detail}
- remediation: check the pgr/ld binary, the fixture link output and that the backend config matches reality; backend=peregrine fails closed on probe failure (§5.5, HM-10 A1)

### HBR-0704

- crate: `hbr-link`
- name: `binary_unavailable`
- message: linker binary is unavailable: {detail}
- remediation: set [link].peregrine in hobereau.toml, the HBR_PGR env var, or put pgr on PATH; ld lives under <DEVELOPER_DIR>/Toolchains/XcodeDefault.xctoolchain/usr/bin

### HBR-0705

- crate: `hbr-link`
- name: `tool_failed`
- message: link tool invocation failed: {detail}
- remediation: check the captured stderr and the ld64-shaped argv; the linker must exit 0 for the action to produce output

### HBR-0706

- crate: `hbr-link`
- name: `output_invalid`
- message: link output is invalid: {detail}
- remediation: the linker must produce a readable Mach-O at the -o path; probe parses it with the object crate (§5.5)

### HBR-0707

- crate: `hbr-link`
- name: `verification_failed`
- message: link verification failed: outputs differ: {detail}
- remediation: the double-linked outputs are not byte-identical; check for nondeterministic inputs or linker flags and re-run hobereau verify

### HBR-0708

- crate: `hbr-link`
- name: `link_library_unsupported`
- message: the linker cannot synthesize the library kind: {kind}
- remediation: ld64 has no flag for this library kind (hidden frameworks have no ld64 spelling): reference the framework binary by path as a static-library token, use a -hidden-l dylib reference, or drive the peregrine backend (HM-27); unknown kinds are refused, never silently dropped

### HBR-0709

- crate: `hbr-link`
- name: `link_key_invalid`
- message: the link key preimage is invalid: {detail}
- remediation: keep object, archive and search paths repo-relative tokens under the worktree root and avoid out-of-root absolute rpaths; SDK identity rides the key's sdk fingerprint, never its argv

### HBR-0710

- crate: `hbr-link`
- name: `pgr_time_json_invalid`
- message: pgr --time-json output is invalid: {detail}
- remediation: the pgr --time-json face is the compact single-line rows/notes interchange (phase token, detail kind, wall time in whole microseconds, permille share; peregrine README M58); re-run the link to regenerate it and check the pgr version against peregrine.lock

### HBR-0711

- crate: `hbr-link`
- name: `dependency_info_invalid`
- message: the -dependency_info record is invalid: {detail}
- remediation: the record is the ld64-family opcode layout peregrine documents (rows sorted by opcode and path; 0x00 linker version, 0x10 inputs, 0x11 missing, 0x40 outputs); re-run the link to regenerate it and check the pgr version against peregrine.lock

### HBR-0712

- crate: `hbr-link`
- name: `peregrine_pin_drift`
- message: the peregrine.lock pin does not match the probed pgr: {detail}
- remediation: install the release pinned in peregrine.lock or update the pin to the probed version after checking the peregrine changelog; backend=auto falls back to ld64 with the drift as the reason, backend=peregrine fails closed

### HBR-0713

- crate: `hbr-link`
- name: `pgr_trace_invalid`
- message: pgr --trace output is invalid: {detail}
- remediation: the pgr --trace face is a Chrome-trace timeline (traceEvents complete events); re-run the link to regenerate it and check the pgr version against peregrine.lock

### HBR-0714

- crate: `hbr-link`
- name: `peregrine_upstream_gap`
- message: a recorded peregrine upstream gap was hit: {detail}
- remediation: check the gap register in hbr-link (hbr_link::upstream_gaps) for the gap id and its note, then pin a release that closes the gap in peregrine.lock; hobereau records upstream gaps and never patches peregrine

### HBR-0715

- crate: `hbr-link`
- name: `archive_write_failed`
- message: the static archive could not be written: {detail}
- remediation: check the member payloads and names (non-empty, unique, no path separators) and that the repo-relative output directory is writable; the deterministic writer builds BSD archives with zero timestamps, ids and mode 644 (HM-28)

### HBR-0716

- crate: `hbr-link`
- name: `archive_invalid`
- message: the static archive is invalid: {detail}
- remediation: rebuild the archive with the deterministic writer (hbr_link::write_archive); the BSD reader needs the !<arch> magic, parseable member headers and in-bounds member sizes, and names the byte position of every broken shape

### HBR-0717

- crate: `hbr-link`
- name: `fat_container_invalid`
- message: the fat container is invalid: {detail}
- remediation: rebuild the container with the deterministic fat writer (hbr_link::lipo_create); the reader needs the FAT_MAGIC or FAT_MAGIC_64 magic (big-endian), in-bounds slice offsets and a non-empty slice set, and names the byte position of every broken shape

### HBR-0718

- crate: `hbr-link`
- name: `cputype_unsupported`
- message: the Mach-O cputype is unsupported: {detail}
- remediation: build for one of the supported cputypes (arm64, x86_64, i386, armv7 — the table in hbr_link::CpuType carries their raw values and page-size alignments); unknown cputypes are refused with this diagnostic, never silently skipped

### HBR-0719

- crate: `hbr-link`
- name: `dsym_uuid_mismatch`
- message: the dSYM dwarf UUID does not match the binary's: {detail}
- remediation: the dSYM bundle must be produced from the same link output it ships with (HM-48 A1); re-run the dsymutil action against the current binary — a stale or foreign dSYM crashes symbolication

### HBR-0720

- crate: `hbr-link`
- name: `dsym_prefix_leak`
- message: the checkout root appears inside the dSYM: {detail}
- remediation: run the dsymutil action with one --object-prefix-map pair per checkout-root path so the dwarf carries only root-independent paths (HM-48 A2); the leak scan refuses the bundle before it can ship

### HBR-0721

- crate: `hbr-link`
- name: `dsym_debug_map_missing`
- message: the linker backend emits no debug map: {detail}
- remediation: peregrine does not emit the debug map dsymutil consumes (upstream gap pgr-debug-map, the D3 history); a dSYM build downgrades to the ld64 backend with this typed diagnostic — never a silent fallback

### HBR-0722

- crate: `hbr-link`
- name: `strip_request_invalid`
- message: the strip request is invalid: {detail}
- remediation: the strip binary must be a repo-relative token and the STRIP_STYLE flag one of the real strip flags (all, -x non-global, -S debugging); check the lowering that produced the strip plan (HM-48 A4)

### HBR-0723

- crate: `hbr-link`
- name: `link_order_cycle`
- message: the link input dependencies form a cycle: {detail}
- remediation: break the static-library dependency cycle (mutually-dependent archives cannot resolve in a single pass — one side must be split or loaded with -force_load); the canonical order is refused, never silently arbitrary

### HBR-0724

- crate: `hbr-link`
- name: `link_order_invalid`
- message: the link order edges are invalid: {detail}
- remediation: fix the graph lowering that produced the order edges: every edge index must name one of the declared link inputs, and a dependency edge means the dependent requires the dependency's symbols (HM-49 A1)

### HBR-0727

- crate: `hbr-link`
- name: `autolink_unsupported`
- message: the backend cannot honor the objects' autolink entries: {detail}
- remediation: the objects carry LC_LINKER_OPTION autolink entries (clang's @import link hints) the selected backend would silently drop; drive the ld64 backend, which honors the entries (verified against ld64's Options.cpp), or recompile the objects with explicit -framework flags instead of autolinking (HM-49 A4; peregrine gap pgr-linker-option)

### HBR-0728

- crate: `hbr-link`
- name: `mergeable_unsupported`
- message: the backend does not support mergeable libraries: {detail}
- remediation: the merged-binary workflow needs a linker capability the pinned backends do not carry (ld64 needs the real-tool probe to pin the mergeable-libraries spelling, peregrine v0.22 does not document one); link without the request or extend the capability table after a real-tool probe (HM-49)

### HBR-0729

- crate: `hbr-link`
- name: `pgrd_proto_mismatch`
- message: the pgrd proto mismatched the pinned contract: pinned {pinned}, daemon {daemon}
- remediation: the resident daemon's PROTO_VERSION does not match the peregrine.lock pin; install the pinned peregrine release or update the pin after checking the changelog; backend=auto falls back to the one-shot pgr then ld64 with this as the reason (HM-59 A1; never guess a foreign proto)

### HBR-0730

- crate: `hbr-link`
- name: `pgrd_frame_malformed`
- message: the pgrd frame is malformed: {detail}
- remediation: the pgrd wire frame is truncated, carries a bad length prefix or trailing bytes, or the transport read failed; check the peregrine version against peregrine.lock and re-run the link; backend=auto falls back (HM-59)

### HBR-0731

- crate: `hbr-link`
- name: `pgrd_tag_unknown`
- message: the pgrd frame carries an unknown tag: {tag}
- remediation: the independent codec received a message tag it does not speak; the daemon may be a newer peregrine than the pinned contract — update peregrine.lock after checking the changelog, or fall back to the one-shot pgr then ld64 (HM-59)

### HBR-0732

- crate: `hbr-link`
- name: `pgrd_image_hash_mismatch`
- message: the warm-relink image hash does not verify: {detail}
- remediation: the resident daemon's warm-relink image hash does not match the SHA-256 of the reassembled image; the client refuses to write an unverifiable image — never a partial output at the final path — and falls back to a cold link (HM-59 A2/A3)

### HBR-0733

- crate: `hbr-link`
- name: `pgrd_daemon_crash`
- message: the resident daemon closed the connection mid-relink: {detail}
- remediation: the resident daemon closed the connection (or the transport errored) after LINK; the previous output is intact — the client wrote nothing to the final path — and falls back to the one-shot pgr then ld64 (HM-59 A3; never a partial output)

### HBR-0734

- crate: `hbr-link`
- name: `platform_flags_refused`
- message: the per-platform link policy refused the request: {detail}
- remediation: the platform must be a canonical linker platform name (macos, ios, tvos, watchos, xros and the -simulator forms); Mac Catalyst's link policy is a later milestone (HM-71) and every unknown name is refused, never guessed (HM-67)

### HBR-0735

- crate: `hbr-link`
- name: `pgrd_dylib_unresolved`
- message: the pgrd path could not resolve the dylib reference: {detail}
- remediation: resolve the reference against a text-based stub over the request's search paths: the daemon path lowers every dylib row from the tbd's install name, version pair and export surface — a name with no stub (or an unparsable one) refuses instead of linking a silently-dropped reference (HM-59 slice d)

### HBR-0736

- crate: `hbr-link`
- name: `debug_dylib_invalid`
- message: the debug-dylib layout is invalid: {detail}
- remediation: the layout plans the documented ENABLE_DEBUG_DYLIB shape (the stub executor keeps the product name as the main binary, the code moves into <name>.debug.dylib with the @rpath/<name>.debug.dylib install name and the stub's @executable_path rpath); name the product the build target builds before planning the layout (HM-96 A1)

### HBR-0801

- crate: `hbr-bundle`
- name: `plan_invalid`
- message: bundle plan is invalid: {detail}
- remediation: the executable source and every resource must be repo-relative paths without '..' or absolute prefixes, and the product name must be non-empty; check the graph builder that assembled the plan

### HBR-0802

- crate: `hbr-bundle`
- name: `plist_keys_missing`
- message: Info.plist is missing required keys: {keys}
- remediation: add the listed keys to the target's Info.plist inputs (INFOPLIST_KEY_* build settings or an explicit entry map); synthesis fills CFBundleExecutable, CFBundleName and CFBundlePackageType from the target, the identifier and versions come from settings

### HBR-0803

- crate: `hbr-bundle`
- name: `assembly_failed`
- message: bundle assembly failed at {path}: {detail}
- remediation: check that the source executable and resources exist and are readable; the copies ride the hbr-fs materialization seam (in-process reflink with a std::fs::copy fallback since HM-05)

### HBR-0804

- crate: `hbr-bundle`
- name: `product_not_assembled`
- message: product {product} is not assembled as a bundle in phase 1
- remediation: phase 1 assembles Application, Framework, Bundle, AppExtension and TestBundle products (a Contents layout); static and dynamic libraries are single files and skip bundle assembly (§5.6, HM-11)

### HBR-0805

- crate: `hbr-bundle`
- name: `tree_unreadable`
- message: bundle tree is unreadable at {path}: {detail}
- remediation: the assembled tree must exist and be readable; re-run the build to re-assemble the bundle before digesting it

### HBR-0806

- crate: `hbr-bundle`
- name: `state_key_invalid`
- message: bundle state key is invalid: {detail}
- remediation: the key preimage must be buildable from domain, fingerprints, sorted input digests and key-affecting settings only; check for absolute paths or non-whitelisted inputs (§5.2)

### HBR-0807

- crate: `hbr-sign`
- name: `signature_inputs_unreadable`
- message: bundle signature inputs are unreadable at {path}: {detail}
- remediation: the bundle tree must be assembled (HM-11) before re-sealing; Contents/Info.plist and Contents/MacOS/<executable> must exist and be readable

### HBR-0808

- crate: `hbr-sign`
- name: `signature_malformed`
- message: existing code signature is malformed: {detail}
- remediation: the executable carries a trailing signature magic that does not parse as an embedded CS_SuperBlob; re-link the binary before re-sealing

### HBR-0809

- crate: `hbr-sign`
- name: `reseal_does_not_fit`
- message: the re-sealed signature does not fit: {detail}
- remediation: the emitted blob exceeds the reserved LC_CODE_SIGNATURE space (or the 32-bit CodeDirectory extent); re-link the binary with additional signature space

### HBR-0810

- crate: `hbr-sign`
- name: `bundle_identifier_missing`
- message: Info.plist carries no CFBundleIdentifier
- remediation: set the bundle identifier via PRODUCT_BUNDLE_IDENTIFIER / INFOPLIST_KEY_CFBundleIdentifier or the [project].bundle_identifier manifest field (HM-12)

### HBR-0811

- crate: `hbr-bundle`
- name: `plist_file_invalid`
- message: the Info.plist input is invalid: {detail}
- remediation: point INFOPLIST_FILE at a repo-relative plist carrying the phase-1 subset (a top-level dict of string, integer, boolean and string-array values); nested dicts, data, dates and reals are refused until their owning milestone teaches the reader; check the file exists at the workspace root

### HBR-0812

- crate: `hbr-bundle`
- name: `bundle_cache_unusable`
- message: the cached bundle is unusable: {detail}
- remediation: the stored action manifest or its content blobs failed to read back (HBR-0110/0111/0109/0103); re-run the build — the bundle consult misses and re-assembles, and the unusable entry is replaced on the next store

### HBR-0813

- crate: `hbr-bundle`
- name: `embed_install_name_unresolved`
- message: embed install name is unresolved: {detail}
- remediation: the recorded install name must be @rpath-prefixed and its subpath must match the installed layout (the framework directory name plus the binary's top-level path) so the synthesized @executable_path rpath resolves it; record the -install_name the link stage ran with (HM-27)

### HBR-0814

- crate: `hbr-bundle`
- name: `embed_source_unreadable`
- message: the embed source framework is unreadable: {detail}
- remediation: assemble the framework first (assemble_framework) so it exists at its repo-relative token under the workspace root; the embed copies the assembled tree, never the raw product

### HBR-0815

- crate: `hbr-bundle`
- name: `stdlib_policy_invalid`
- message: the swift-stdlib policy is invalid: {detail}
- remediation: the platform must be a canonical Apple platform name (macos, ios, tvos, watchos, visionos) and the deployment target a dotted numeric version; extend the policy table through a docs milestone when a new platform arrives

### HBR-0816

- crate: `hbr-bundle`
- name: `resource_bundle_invalid`
- message: the SwiftPM resource bundle is invalid: {detail}
- remediation: a resource bundle must be a repo-relative directory ending in .bundle (the <Pkg>_<Target>.bundle SwiftPM record); assemble it before bundling so the whole directory installs into Contents/Resources

### HBR-0817

- crate: `hbr-bundle`
- name: `companion_invalid`
- message: the watch companion bundle is invalid: {detail}
- remediation: a watch companion embeds only into an iOS application host, as an Application-shaped watchOS bundle with no companion of its own; assemble the watch app as a flat watchOS bundle first (HM-67)

### HBR-0818

- crate: `hbr-bundle`
- name: `device_family_invalid`
- message: TARGETED_DEVICE_FAMILY is invalid: {detail}
- remediation: set TARGETED_DEVICE_FAMILY to a comma-separated list of integers (the Xcode spelling, e.g. "1,2"; 1 iPhone, 2 iPad, 3 Apple TV, 4 Apple Watch, 6 Apple Vision Pro); fix the setting or drop it to use the platform default

### HBR-0819

- crate: `hbr-bundle`
- name: `backdeploy_dylib_invalid`
- message: the back-deployment dylib is invalid: {detail}
- remediation: a back-deployment Swift library must be a repo-relative .dylib token (the staged toolchain dylib, e.g. build/libswift_Concurrency.dylib); stage the dylib into the worktree before planning the bundle (HM-67)

### HBR-0820

- crate: `hbr-bundle`
- name: `extension_invalid`
- message: the embedded extension bundle is invalid: {detail}
- remediation: an extension embeds only into an application host on the same platform, as an AppExtension-shaped .appex bundle carrying no embeds of its own; assemble the extension plan first and give it an extension point (HM-68)

### HBR-0821

- crate: `hbr-bundle`
- name: `extension_point_unknown`
- message: the extension point is unknown: {detail}
- remediation: use one of the catalog's NSExtensionPointIdentifier spellings (see hbr-bundle's extension module); a new Apple extension point enters the catalog append-only through a docs milestone, never as a guessed row

### HBR-0822

- crate: `hbr-bundle`
- name: `identifier_prefix_invalid`
- message: the embedded bundle identifier is not prefixed by the host's: {detail}
- remediation: give the embedded bundle a CFBundleIdentifier that starts with the host's identifier plus a dot-separated suffix (the host dev.example.app embeds dev.example.app.widget); check the PRODUCT_BUNDLE_IDENTIFIER settings of the host and the embed

### HBR-0823

- crate: `hbr-bundle`
- name: `app_clip_invalid`
- message: the embedded App Clip is invalid: {detail}
- remediation: an App Clip embeds only into an iOS application host, as an Application-shaped iOS bundle carrying no embeds of its own, one slot per app; plan the clip with its own target and prefix its identifier with the host's (HM-68)

### HBR-0824

- crate: `hbr-bundle`
- name: `xpc_service_invalid`
- message: the embedded XPC service is invalid: {detail}
- remediation: an XPC service embeds only into an application host on the same platform, as a Bundle-shaped service bundle; plan the service target first and install it through with_xpc_service (HM-68)

### HBR-0825

- crate: `hbr-bundle`
- name: `xcframework_invalid`
- message: the XCFramework plan is invalid: {detail}
- remediation: every slice must carry a repo-relative library path, a canonical platform, at least one architecture and a unique (platform, variant) slot, and the framework name must be non-empty; assemble each slice's library first (HM-69)

### HBR-0826

- crate: `hbr-bundle`
- name: `swiftinterface_invalid`
- message: the swiftinterface is invalid: {detail}
- remediation: a library-evolution slice must declare a swiftinterface the evolution build emitted (carrying the // swift-module- marker header); re-run the swift compile with library evolution enabled before the xcframework stage (HM-69)

### HBR-0827

- crate: `hbr-bundle`
- name: `slice_not_found`
- message: no xcframework slice matches the request: {detail}
- remediation: consume a platform the xcframework includes (the AvailableLibraries entries list the SupportedPlatform, SupportedArchitectures and Variant slots); create the xcframework with the missing platform's slice first (HM-68)

### HBR-0828

- crate: `hbr-bundle`
- name: `platform_plan_collision`
- message: the per-platform bundle plan collides: {detail}
- remediation: declare each platform once in the target's platforms list; the multi-platform planner plans one bundle per supported platform into its own build/<platform>/ dir (HM-71 A2)

### HBR-0829

- crate: `hbr-bundle`
- name: `catalyst_version_map_incomplete`
- message: the Catalyst version map is incomplete: {detail}
- remediation: supply the SDK probe's recorded (macos, ios) version pairs — the mapping is SDK data, never a built-in constant (HM-71 A3); a Catalyst plan without its recorded macOS row refuses

### HBR-0901

- crate: `hbr-cli`
- name: `manifest_invalid`
- message: hobereau.toml is invalid: {detail}
- remediation: fix the manifest per the §7 phase-1 schema ([project] with name, platforms, min_os; optional [toolchain], [link], [cache], [build] sections)

### HBR-0902

- crate: `hbr-cli`
- name: `orchestration`
- message: build orchestration failed: {detail}
- remediation: check the Package.swift subset (HM-08), the target source layout and the toolchain probe (HBR_DEVELOPER_DIR); the underlying diagnostic names the stage

### HBR-0903

- crate: `hbr-cli`
- name: `verify_mirror`
- message: verify mirror failed: {detail}
- remediation: the scratch mirror copies package inputs (Package.swift, sources, resources) into a fresh root; check disk space and permissions

### HBR-0904

- crate: `hbr-cli`
- name: `clean`
- message: clean failed: {detail}
- remediation: remove <repo>/build and <repo>/.hobereau manually if the removal keeps failing; the global cache is never touched by clean

### HBR-0905

- crate: `hbr-cli`
- name: `usage`
- message: usage error: {detail}
- remediation: run `hobereau <command> --help` for the exact surface: doctor | plan | build | clean | cache (stats | gc | verify) | verify | why | graph | diff | explain with --repo, --json, --dry-run, --jobs, --linker, --verify-cas, --verbose

### HBR-0906

- crate: `hbr-cli`
- name: `cache_failed`
- message: cache operation failed: {detail}
- remediation: check the cache directory for permissions and disk space; `hobereau cache verify` quarantines corrupt blobs and `hobereau cache gc` sweeps blobs no repo state or action-cache manifest references

### HBR-0907

- crate: `hbr-cli`
- name: `why_unmatched`
- message: no build evidence matches the query: {query}
- remediation: run `hobereau build` first — why reads the per-repo state and the build journals; query a target name (HelloApp), a repo-relative file (Sources/HelloApp/main.swift) or an action id (swiftc:<module>, scan:<module>, link:<target>, bundle:<target>)

### HBR-0908

- crate: `hbr-cli`
- name: `diff_unreadable`
- message: diff cannot read the artifacts: {detail}
- remediation: diff compares two repo-relative files (Mach-O, parsed headers, load commands, sections and symbols) or two directories (bundle trees); check both paths exist under the worktree root and form a file pair or a directory pair

### HBR-0909

- crate: `hbr-cli`
- name: `explain_unknown_code`
- message: no diagnostic is registered under {code}
- remediation: the registered codes live in crates/hbr-diag/registry.toml with their owning blocks; explain prints the long-form text for every registered HBR-xxxx code

### HBR-0910

- crate: `hbr-cli`
- name: `init_refuses_overwrite`
- message: hobereau.toml exists at {root}; pass --force to overwrite it
- remediation: rerun with --force to overwrite the existing manifest, or keep it and edit it by hand; init never rewrites an existing manifest without the flag

### HBR-0911

- crate: `hbr-cli`
- name: `profile_journal_invalid`
- message: the profile command cannot read the journal at {path}: {detail}
- remediation: pass the NDJSON journal a build wrote under .hobereau/journal (or any file JournalReader::read_all parses); the profile command answers any journal path

### HBR-0912

- crate: `hbr-cli`
- name: `ship_resource_unsupported`
- message: the resource {path} ({kind}) compiles only through {tool}, which does not run on a Linux host: {options}
- remediation: route the compile through remote execution on a macOS worker (the hbr-remote RemoteRunner decorates the tool seam, HM-99) or drop the resource; an asset catalog can also wait for the native .car engine (HM-74, pending its go/no-go ADR) — `hobereau doctor --host linux` lists every unsupported resource

### HBR-0913

- crate: `hbr-cli`
- name: `ship_macos_process`
- message: the Linux ship path invoked {tool}, a macOS-only process; the zero-macOS-process contract refuses it
- remediation: the ship path never spawns macOS tools: the re-seal (hbr-sign) and the archive (hbr-dist) run in process; route a closed resource tool through remote execution on a macOS worker (HM-99) and report the invocation if the path itself issued it

### HBR-0914

- crate: `hbr-cli`
- name: `ship_source_invalid`
- message: the Linux ship path compiles exactly one Swift source; the app {app} carries {count}
- remediation: give the app exactly one Swift entry source (the hbr-sdk cross-compile lane compiles one file, HM-101); an app with several sources waits for that lane to grow a module compile

### HBR-0915

- crate: `hbr-cli`
- name: `ship_preflight_failed`
- message: the preflight over {ipa} reported {count} error-severity findings; the IPA is not validated: {evidence}
- remediation: fix every error-severity finding the preflight report names (HM-84's rules carry each remediation) and ship again; the store refuses the artifact otherwise

### HBR-0917

- crate: `hbr-cli`
- name: `test_stream_unreadable`
- message: the recorded swift-testing event stream for {target} does not read: {detail}
- remediation: run `hobereau test` once — the real runner records its stream at .hobereau/test-streams/<target>.jsonl through the documented --event-stream-output-path, and the list reads the same bytes through the real hbr-test parser

### HBR-0918

- crate: `hbr-cli`
- name: `test_lane_unavailable`
- message: the test target {target} rides the {lane} lane, which runs only on a macOS host
- remediation: run the xctest lanes on macOS (the corpus lane in CI carries them); the swift-testing lane is the host-independent surface this command drives

### HBR-0919

- crate: `hbr-cli`
- name: `test_runner_unavailable`
- message: the swift toolchain does not answer on this host: {detail}
- remediation: install a Swift toolchain (swift.org) so `swift test` can run; the run mode spawns the real runner through the sanctioned ToolDriver seam and never fakes a run

### HBR-0920

- crate: `hbr-cli`
- name: `preimage_leak`
- message: key preimage for {action} leaks an absolute path at {field}: {path}
- remediation: rewrite the producer's argv against the worktree root through the sanctioned KeyRewriter seam (hbr-cas) so only @repo/@cas/@sdk/@toolchain-anchored tokens enter a key; the preimage contract (A.6) admits no absolute paths

### HBR-0921

- crate: `hbr-cli`
- name: `preimage_unparsable`
- message: recorded key preimage for {action} does not reconstruct: {detail}
- remediation: rebuild so the journal records a fresh preimage rendering; the doctor diffs only renderings the hbr-cas explain shape reconstructs and never guesses a field

### HBR-0922

- crate: `hbr-cli`
- name: `build_journal_unrecorded`
- message: no journal records build {build}
- remediation: run `hobereau build` first; diff-builds compares the journals of two recorded builds under the configured cache directory

### HBR-0923

- crate: `hbr-cli`
- name: `help_topic_unknown`
- message: help topic {topic} is not one of the registered topics
- remediation: run `hobereau help topics` for the topic list; `hobereau help <subcommand>` renders the subcommand's own help

### HBR-0924

- crate: `hbr-cli`
- name: `config_key_unknown`
- message: config key {key} is not a writable config key
- remediation: run `hobereau config list` for the writable keys; `config set` writes the user layer only, the manifest and the HBR_* env keep their precedence

### HBR-0925

- crate: `hbr-cli`
- name: `config_value_invalid`
- message: config value for {key} is invalid: {detail}
- remediation: check the value against the key's schema in the layered configuration; `config get <key>` shows the effective value and the layer that won before the write

### HBR-0926

- crate: `hbr-cli`
- name: `config_write_failed`
- message: the user config cannot be written: {detail}
- remediation: check the file's permissions at the reported path; the write rides the atomic seam, so a failed write never truncates the existing user config

### HBR-0927

- crate: `hbr-cli`
- name: `config_editor_unavailable`
- message: no editor is available for config edit: {detail}
- remediation: export EDITOR (or VISUAL) to the editor binary's name or path; `config edit` spawns that editor over the user config file and saves through the atomic seam

### HBR-0928

- crate: `hbr-cli`
- name: `upgrade_check_failed`
- message: the upgrade check failed: {detail}
- remediation: check the network and retry; the upgrade check is the only networked surface and never runs implicitly, so an offline host answers typed instead of phoning home

### HBR-0929

- crate: `hbr-cli`
- name: `upgrade_apply_refused`
- message: the upgrade apply refused: {detail}
- remediation: check the downloaded archive's layout and the reported reason; apply replaces the running binary only after the archive extracts a `hobereau` file and the replacement moves atomically

### HBR-0930

- crate: `hbr-cli`
- name: `doctor_fix_failed`
- message: the doctor safe fix for {check} failed: {detail}
- remediation: fix the reported cause by hand and rerun `hobereau doctor --fix`; the fix pass reports every check it repaired and never touches a check without a known safe fix

### HBR-0931

- crate: `hbr-cli`
- name: `plan_fingerprint_store_invalid`
- message: the plan fingerprint store is unusable: {detail}
- remediation: re-plan whole; the store is discarded and rebuilt from the fresh fingerprints

### HBR-0932

- crate: `hbr-cli`
- name: `support_bundle_refused`
- message: the support bundle was refused: {detail}
- remediation: the bundle's contents carried redacted material (a registered secret, the absolute home path or the username); remove the source of the leak and re-plan the bundle

### HBR-0933

- crate: `hbr-cli`
- name: `crash_report_internal`
- message: internal error: {detail} (the crash report is at {path})
- remediation: inspect the crash report file and attach the reviewed support bundle when reporting; nothing was sent anywhere

### HBR-0934

- crate: `hbr-cli`
- name: `unstable_disabled`
- message: the unstable feature {feature} is not enabled, which {surface} needs
- remediation: run hobereau unstable list for the registered features and their description; enable the gate with --unstable <feature> (repeatable) or the [unstable] features table in hobereau.toml

### HBR-0935

- crate: `hbr-cli`
- name: `project_frontier_invalid`
- message: the project root carries no usable project frontier: {detail}
- remediation: place a Package.swift or an .xcodeproj at the selected project root; Package.swift wins when both are present, and a root carrying several .xcodeproj bundles must select one with --project

### HBR-1001

- crate: `xtask`
- name: `front_matter_invalid`
- message: milestone front matter is invalid: {milestone}: {detail}
- remediation: fix the milestone file's YAML front matter; every field from ROADMAP section C.10 must be present and parsable

### HBR-1002

- crate: `xtask`
- name: `dependency_reference_invalid`
- message: milestone dependency reference is invalid: {milestone} -> {dep}: {detail}
- remediation: reference an existing lower-ID milestone file in depends_on; IDs are execution order so dependencies always have lower IDs

### HBR-1003

- crate: `xtask`
- name: `index_mismatch`
- message: milestone does not match the ROADMAP index: {milestone}: {detail}
- remediation: reconcile the milestone front matter with its ROADMAP section B.2 row; the plan changes only through a docs milestone

### HBR-1004

- crate: `xtask`
- name: `gate_failed`
- message: gate failed: {gate} exited {exit}
- remediation: fix the reported gate failure and re-run cargo xtask gates; never merge red

### HBR-1005

- crate: `xtask`
- name: `file_unreadable`
- message: repository file unreadable: {path}
- remediation: run the command from a clean checkout of the repository

### HBR-1006

- crate: `hbr-exec`
- name: `spawn`
- message: required tool failed to spawn: {tool}
- remediation: check that the tool exists under the active toolchain's usr/bin; run hobereau doctor for the per-check report

### HBR-1007

- crate: `hbr-exec`
- name: `timeout`
- message: tool exceeded its timeout: {tool}
- remediation: raise the request timeout for slow tools, or fix the tool hang; the whole process group was killed

### HBR-1008

- crate: `hbr-exec`
- name: `spill`
- message: output spill write failed: {path}
- remediation: check that the configured spill directory exists and is writable under the cache tmp root

### HBR-1009

- crate: `hbr-exec`
- name: `stdin`
- message: tool stdin write failed: {tool}
- remediation: check that the tool reads stdin before exiting, or drop the stdin payload from the request

### HBR-1010

- crate: `hbr-exec`
- name: `group_kill`
- message: process group kill failed for pid {pid}
- remediation: report a bug: the timed-out process group could not be signalled and may still be running

### HBR-1011

- crate: `hbr-exec`
- name: `invalid_request`
- message: tool request is invalid: {detail}
- remediation: build requests through the ToolRequest constructor so argv is never empty

### HBR-1012

- crate: `hbr-exec`
- name: `manifest_invalid`
- message: build manifest is invalid: {detail}
- remediation: regenerate the capture with `cargo xtask argv-oracle refresh` on a macOS host with Xcode (ADR-0018); the recorded manifest must carry the llbuild commands section with string args arrays

### HBR-1101

- crate: `hbr-events`
- name: `journal_open`
- message: journal open failed: {path}
- remediation: check cache directory permissions and free space for the journals directory

### HBR-1102

- crate: `hbr-events`
- name: `journal_write`
- message: journal write failed: {path}
- remediation: check cache directory permissions and free space for the journals directory

### HBR-1103

- crate: `hbr-events`
- name: `journal_invalid_line`
- message: journal line is not a valid entry: {detail}
- remediation: journals are append-only NDJSON; keep the damaged file for inspection and rebuild

### HBR-1104

- crate: `hbr-events`
- name: `event_invalid`
- message: event payload does not match its kind: {detail}
- remediation: build events through the typed Event constructors so every field matches its kind

### HBR-1105

- crate: `hbr-events`
- name: `build_id_invalid`
- message: build id is not journal-file-safe: {detail}
- remediation: use ids of lowercase letters, digits, hyphens and underscores with no path separators

### HBR-1106

- crate: `hbr-events`
- name: `redactor_invalid`
- message: redactor registration is invalid: {detail}
- remediation: register non-empty secrets; the empty string would redact every output line

### HBR-1107

- crate: `hbr-events`
- name: `trace_invalid`
- message: trace document is not a valid Trace Event Format document: {detail}
- remediation: export traces through the hbr-events Perfetto exporter so every event carries name, cat, ph, ts, pid and tid

### HBR-1108

- crate: `hbr-events`
- name: `events_profile_invalid`
- message: the journal cannot yield a coherent profile: {detail}
- remediation: check the journal's action events: the recorded graph must be acyclic and every action must belong to one build

### HBR-1109

- crate: `hbr-events`
- name: `events_attribution_invalid`
- message: compiler timing artifact cannot be ingested: {detail}
- remediation: pass the raw compiler artifact: clang -ftime-trace JSON (trace events) or a swiftc -stats-output-dir JSON file; the readers are tolerant of unknown records but not of malformed JSON

### HBR-1110

- crate: `hbr-events`
- name: `preimage_invalid`
- message: key preimage rendering is invalid: {detail}
- remediation: emit preimages through Event::KeyPreimage so the payload is the KeyPreimage::explain object; a malformed rendering is never diffed, it refuses

### HBR-1201

- crate: `hbr-xcconfig`
- name: `xcconfig_syntax`
- message: xcconfig syntax error: {detail}
- remediation: fix the line at the reported span; assignments are KEY[conditions] = value and directives are #include and #include? with quoted paths

### HBR-1202

- crate: `hbr-xcconfig`
- name: `xcconfig_include_missing`
- message: could not find included file: {detail}
- remediation: check the quoted path against the including file's directory, or the DEVELOPER_DIR form for paths under <DEVELOPER_DIR>, or use the optional #include? form

### HBR-1203

- crate: `hbr-xcconfig`
- name: `xcconfig_include_cycle`
- message: include cycle skipped: {detail}
- remediation: remove the include that closes the cycle; the whole cycle path is named in the message

### HBR-1204

- crate: `hbr-xcconfig`
- name: `xcconfig_unreadable`
- message: xcconfig file is unreadable: {detail}
- remediation: check that the file is a readable regular file with UTF-8 content

### HBR-1301

- crate: `hbr-resources`
- name: `resource_rule_invalid`
- message: resource rule is invalid: {rule}: {detail}
- remediation: declare every rule with a non-empty match suffix (the longest declared suffix wins), at least one output and, for a delegated engine, the tool name the delegation would run

### HBR-1302

- crate: `hbr-resources`
- name: `resource_input_missing`
- message: resource input is missing or unreadable: {path}: {detail}
- remediation: check that every input named by the rule consult exists under the workspace root and is readable; the compile never invents inputs

### HBR-1303

- crate: `hbr-resources`
- name: `resource_plist_invalid`
- message: xml plist is invalid: {path}: {detail}
- remediation: write the plist inside the supported XML subset (a top-level dict or array of string, integer, real, boolean, data and date values); the detail carries the byte position of the first offending input

### HBR-1304

- crate: `hbr-resources`
- name: `resource_plist_compile_failed`
- message: binary plist compile refused: {detail}
- remediation: give every dictionary a string key and keep the value tree inside the supported subset (string, integer, real, boolean, data, date, array, dict); the writer is deterministic, so equal inputs compile to equal bytes

### HBR-1305

- crate: `hbr-resources`
- name: `resource_strings_invalid`
- message: .strings syntax error: {path}:{line}: {detail}
- remediation: write each entry as a quoted key, '=', a quoted value and a ';' separator, with // and /* */ comments allowed; escapes are \n, \t, \r, \\, \" and octal or \UXXXX code points

### HBR-1306

- crate: `hbr-resources`
- name: `resource_stringsdict_invalid`
- message: .stringsdict is invalid: {path}: {detail}
- remediation: give every plural entry an NSStringLocalizedFormatKey, an NSStringFormatSpecTypeKey of NSStringPluralRuleType, an NSStringFormatValueTypeKey and at least one plural category (zero, one, two, few, many, other)

### HBR-1307

- crate: `hbr-resources`
- name: `resource_catalog_invalid`
- message: .xcstrings is invalid: {path}: {detail}
- remediation: write a JSON object with a sourceLanguage, a strings dictionary keyed by the source string and a version of 1.0; unknown top-level keys fail closed

### HBR-1308

- crate: `hbr-resources`
- name: `resource_catalog_localization_invalid`
- message: .xcstrings localization is invalid: {path}: {locale}/{key}: {detail}
- remediation: give each localization either a stringUnit or a variations object — never both — with a stringUnit state of new, translated or needs_review and a non-empty value, and plural categories limited to zero, one, two, few, many and other

### HBR-1309

- crate: `hbr-resources`
- name: `resource_development_region_strings_missing`
- message: development region {development_region} is missing strings keys: {missing_keys}
- remediation: add the listed keys to the development language's localizations (its .strings source, catalog source language or development-region .lproj table) so the runtime fallback resolves every key the other locales carry

### HBR-1310

- crate: `hbr-resources`
- name: `resource_privacy_invalid`
- message: .xcprivacy is invalid: {path}: {detail}
- remediation: declare all four top-level keys (NSPrivacyTracking, NSPrivacyTrackingDomains, NSPrivacyCollectedDataTypes, NSPrivacyAccessedAPITypes) with an accessed-API entry carrying NSPrivacyAccessedAPIType and a non-empty NSPrivacyAccessedAPITypeReasons array

### HBR-1311

- crate: `hbr-resources`
- name: `resource_privacy_reason_unknown`
- message: .xcprivacy declares unknown required-reason code {reason} for {category}
- remediation: declare only reason codes from Apple's required-reason table for the named category (the accepted set lives in the hbr-resources privacy module); an unknown code is refused, never silently accepted

### HBR-1312

- crate: `hbr-resources`
- name: `resource_output_write_failed`
- message: resource output write failed: {path}: {detail}
- remediation: check that the output directory's parent chain exists and is writable; the compile creates the leaf directories it needs and never writes outside the declared output root

### HBR-1313

- crate: `hbr-resources`
- name: `resource_cache_unusable`
- message: cached resource consult is unusable: {detail}
- remediation: check that the action cache and content store directories are readable and writable; an unreadable stored manifest degrades the consult to an honest miss and is replaced by the re-compile's put

### HBR-1314

- crate: `hbr-resources`
- name: `resource_key_invalid`
- message: resource action key is invalid: {detail}
- remediation: feed the key builder content digests from blake3 in the lowercase hex form the CAS stores them under

### HBR-1315

- crate: `hbr-resources`
- name: `resource_engine_unsupported`
- message: resource engine is not available natively: {engine}: {detail}
- remediation: either replace the rule's delegated engine with a native one or wait for the delegation milestone that wires the named tool; a tool-engine rule refuses to compile rather than silently faking a tool run

### HBR-1316

- crate: `hbr-resources`
- name: `resource_device_variation_unknown`
- message: .xcstrings device variation is unknown: {path}: {device}
- remediation: use one of the Apple device modifiers iphone, ipad, mac, tv or watch for the variations.device keys; unknown devices fail closed

### HBR-1317

- crate: `hbr-resources`
- name: `resource_asset_contents_invalid`
- message: asset catalog is invalid: {path}: {detail}
- remediation: restore every file the catalog's Contents.json sets reference (the detail lists each missing or offending file), keep every Contents.json a valid JSON object and every reference inside the catalog directory; the pre-validation runs before actool is ever invoked

### HBR-1318

- crate: `hbr-resources`
- name: `resource_asset_tool_unavailable`
- message: asset tool is unavailable on this host: {tool}: {detail}
- remediation: compile asset catalogs on a macOS host with Xcode's actool, or route the action through remote execution once that lane is wired; actool ships with the Xcode toolchain and hobereau never simulates a tool run

### HBR-1319

- crate: `hbr-resources`
- name: `resource_asset_tool_diagnostics`
- message: asset tool reported catalog errors: {detail}
- remediation: fix the catalog issues the tool listed (the detail carries each entry's type, position and message); an unknown diagnostic severity fails closed, it is never downgraded to a warning

### HBR-1320

- crate: `hbr-resources`
- name: `resource_asset_tool_run_failed`
- message: asset tool run failed: {detail}
- remediation: check that the tool exists on the host and that its stdout is the xml1 plist document the documented argv requests; the consult is retried only after the catalog tree or the tool fingerprint changes

### HBR-1321

- crate: `hbr-resources`
- name: `resource_asset_plist_merge_invalid`
- message: asset info plist merge refused: {detail}
- remediation: merge plist documents whose top level is a dictionary; the merge keeps the base's value on a collision (the build settings are authoritative) and records every collision in the report

### HBR-1322

- crate: `hbr-resources`
- name: `resource_ib_plan_invalid`
- message: interface builder plan is invalid: {input}: {detail}
- remediation: plan only .xib and .storyboard inputs that exist under the workspace root, with every associated strings import present; the plan is validated before ibtool is ever invoked

### HBR-1323

- crate: `hbr-resources`
- name: `resource_ib_tool_unavailable`
- message: interface builder tool is unavailable on this host: {tool}: {detail}
- remediation: compile and link interface builder files on a macOS host with Xcode's ibtool, or route the action through remote execution once that lane is wired; ibtool ships with the Xcode toolchain and hobereau never simulates a tool run

### HBR-1324

- crate: `hbr-resources`
- name: `resource_ib_tool_diagnostics`
- message: interface builder tool reported document errors: {detail}
- remediation: fix the document issues the tool listed (the detail carries each entry's message and its file and line span where the XML provided them); the errors document is never downgraded to a warning

### HBR-1325

- crate: `hbr-resources`
- name: `resource_ib_tool_run_failed`
- message: interface builder tool run failed: {detail}
- remediation: check that the tool exists on the host and that its stdout is the xml1 plist document the documented argv requests; the consult is retried only after the input or the tool fingerprint changes

### HBR-1326

- crate: `hbr-resources`
- name: `resource_metal_plan_invalid`
- message: metal plan is invalid: {input}: {detail}
- remediation: plan only .metal inputs that exist under the workspace root, with MTL_* settings the documented mapping accepts (MTL_ENABLE_DEBUG_INFO is NO, YES, WITH_SOURCE or INCLUDE_SOURCE) and a non-empty library output token; the plan is validated before metal is ever invoked

### HBR-1327

- crate: `hbr-resources`
- name: `resource_metal_tool_unavailable`
- message: metal tool is unavailable on this host: {tool}: {detail}
- remediation: compile and link metal shaders on a macOS host with Xcode's metal (the Metal toolchain component installs with xcodebuild -downloadComponent metalToolchain), or route the action through remote execution once that lane is wired; hobereau never simulates a tool run

### HBR-1328

- crate: `hbr-resources`
- name: `resource_metal_depfile_invalid`
- message: metal depfile is invalid: {path}: {detail}
- remediation: regenerate the depfile by re-running the shader compile; the depfile must be the documented GCC subset (target: dependencies rules, backslash continuations, no variable references) so the header invalidation keys on real inputs

### HBR-1329

- crate: `hbr-resources`
- name: `resource_metal_tool_run_failed`
- message: metal tool run failed: {detail}
- remediation: check that the metal tool resolves on the host and that the shader sources compile; the consult is retried only after the shader, a discovered header or the tool fingerprint changes

### HBR-1330

- crate: `hbr-resources`
- name: `resource_models_plan_invalid`
- message: models plan is invalid: {input}: {detail}
- remediation: plan only .xcdatamodeld and .xcmappingmodel inputs that exist under the workspace root — .rcproject is the Reality Composer FENCE and is never compiled — with the App Intents extraction fields set and every const-value output present (the extraction runs after the Swift module compile, so its inputs must exist first)

### HBR-1331

- crate: `hbr-resources`
- name: `resource_models_tool_unavailable`
- message: models tool is unavailable on this host: {tool}: {detail}
- remediation: compile core data models and extract app intents metadata on a macOS host with Xcode's momc, mapc and appintentsmetadataprocessor, or route the action through remote execution once that lane is wired; hobereau never simulates a tool run

### HBR-1332

- crate: `hbr-resources`
- name: `resource_models_tool_run_failed`
- message: models tool run failed: {detail}
- remediation: check that the tool resolves on the host and that the model source compiles; the consult is retried only after the model, its const-value inputs or the tool fingerprint changes

### HBR-1404

- crate: `hbr-sign`
- name: `signing_identity_unreadable`
- message: signing identity is unreadable: {detail}
- remediation: check the PKCS#12 container or PEM chain and the password; the container must decode as PFX (RFC 7292) with a PBES2-protected key bag, or the PEM must carry a PKCS#8 key and certificate chain

### HBR-1405

- crate: `hbr-sign`
- name: `signing_identity_key_unsupported`
- message: signing identity key algorithm is unsupported: {detail}
- remediation: the identity key must be an ECDSA P-256 key (OID 1.2.840.10045.2.1 with the prime256v1 curve) or an RSA key (OID 1.2.840.113549.1.1.1); re-encode the PKCS#12 or PEM with a supported algorithm

### HBR-1406

- crate: `hbr-sign`
- name: `cms_malformed`
- message: the CMS signature blob is malformed: {detail}
- remediation: the signature slot must carry a BlobWrapper over a detached CMS SignedData (RFC 5652) with a signerInfos entry; re-seal the image

### HBR-1407

- crate: `hbr-sign`
- name: `cms_signature_invalid`
- message: the CMS signature does not verify: {detail}
- remediation: the signed attributes must be signed by the signer certificate's public key with the named signature algorithm; the seal was mutated or the identity does not match, re-seal

### HBR-1408

- crate: `hbr-sign`
- name: `cms_chain_unverified`
- message: the CMS certificate chain does not verify: {detail}
- remediation: the CMS must embed the full chain and each certificate must be signed by its issuer; append the issuer certificates to the identity or the container

### HBR-1409

- crate: `hbr-sign`
- name: `certificate_expired`
- message: certificate expired or not yet valid: {detail}
- remediation: renew the signing certificate; the verification still reports the cryptographic checks, the expiry is a warning, never a silent pass

### HBR-1410

- crate: `hbr-sign`
- name: `timestamp_unreachable`
- message: the timestamp authority is unreachable: {detail}
- remediation: the RFC 3161 timestamp request is explicit network I/O; check the authority URL and connectivity, or sign without a timestamp

### HBR-1411

- crate: `hbr-sign`
- name: `timestamp_refused`
- message: the timestamp authority refused the request: {detail}
- remediation: the authority returned a non-granted PKIStatus; check the request nonce, policy and certificate requirement against the authority's policy

### HBR-1412

- crate: `hbr-sign`
- name: `designated_requirement_invalid`
- message: the designated requirement is invalid: {detail}
- remediation: the requirement program must compile to the codesign opcode set (RFC-mirrored codesign requirement syntax); check the template fields (team identifier, bundle identifier, anchor)

### HBR-1413

- crate: `hbr-sign`
- name: `entitlements_invalid`
- message: the entitlements payload is invalid: {detail}
- remediation: the XML entitlements must parse as a plist dictionary of string, bool, integer or array-of-strings values before the DER form is derived; fix the payload and re-seal

### HBR-1414

- crate: `hbr-sign`
- name: `profile_unreadable`
- message: provisioning profile is unreadable: {detail}
- remediation: the file must decode as a .mobileprovision/.provisionprofile container: a CMS SignedData wrapper over an XML plist payload, or the raw XML plist; re-download the profile from the Apple developer portal

### HBR-1415

- crate: `hbr-sign`
- name: `profile_cms_invalid`
- message: provisioning profile signature is invalid: {detail}
- remediation: the profile's CMS wrapper does not verify under its embedded chain (or the messageDigest does not cover the payload); re-download the profile from the Apple developer portal and check the system clock

### HBR-1416

- crate: `hbr-sign`
- name: `profile_payload_invalid`
- message: provisioning profile payload is invalid: {detail}
- remediation: the profile payload must be an XML plist carrying at least Name and UUID alongside the Entitlements dictionary; re-download the profile from the Apple developer portal

### HBR-1501

- crate: `hbr-dist`
- name: `asc_key_unreadable`
- message: the App Store Connect API key is unreadable: {detail}
- remediation: decode the key material as a PKCS#8 EC private key (the .p8 file Apple issues) or a raw 32-byte P-256 scalar before building the client; re-download the key from the App Store Connect users-and-access page

### HBR-1502

- crate: `hbr-dist`
- name: `asc_jwt_sign_failed`
- message: the ES256 token signature failed: {detail}
- remediation: the signing key must be a P-256 EC key whose arithmetic the signer supports; verify the key material and the token claims, then rebuild the bearer token

### HBR-1503

- crate: `hbr-dist`
- name: `asc_writes_blocked`
- message: a write operation was refused because writes are not allowed: {op}
- remediation: writes are dry-run by default: plan the write for a preview, or pass --allow-writes to enable creating, patching and deleting App Store Connect records

### HBR-1504

- crate: `hbr-dist`
- name: `asc_request_invalid`
- message: the App Store Connect request is invalid: {detail}
- remediation: the request path, query or body must match the ASC wire shapes (the /v1 resources and the JSON:API envelope); check the operation's parameters and rebuild the request

### HBR-1505

- crate: `hbr-dist`
- name: `asc_response_invalid`
- message: the App Store Connect response does not parse: {detail}
- remediation: the response body must be the JSON:API envelope the ASC API documents (a data array of typed resources); verify the recorded fixture or the transport payload before extracting resources

### HBR-1506

- crate: `hbr-dist`
- name: `export_profile_unmatched`
- message: the export found no matching provisioning profile: {detail}
- remediation: match the export method against a profile of its class (app-store-connect and developer-id take the device-less distribution profiles, release-testing the device-bound ad-hoc ones, debugging the development ones, enterprise the ProvisionsAllDevices ones) or pin one with the provisioningProfiles map; the explanation names every refusing rule with its fix

### HBR-1507

- crate: `hbr-dist`
- name: `preflight_input_invalid`
- message: the preflight input is not a supported bundle: {detail}
- remediation: point the preflight at an .app directory, an .xcarchive or the .ipa the export writes; the input must be a complete bundle whose Info.plist, binaries and privacy manifest read

### HBR-1508

- crate: `hbr-dist`
- name: `ipa_container_unreadable`
- message: the IPA container does not read: {detail}
- remediation: the preflight reads the stored (uncompressed) IPA containers hobereau writes; export with hobereau or point the preflight at the .app or .xcarchive tree

### HBR-1509

- crate: `hbr-dist`
- name: `notary_response_invalid`
- message: the Notary API response does not parse: {detail}
- remediation: the notary service answers with the {data, meta} envelopes its documentation publishes (the submission record, the status report with the documented In Progress / Accepted / Rejected / Invalid status strings, and the log-URL record); verify the recorded fixture or the transport payload against those shapes before parsing

### HBR-1510

- crate: `hbr-dist`
- name: `notary_log_issue`
- message: the notarization log reports an issue: {detail}
- remediation: fix every issue the notary service reports and submit again; the issue's doc URL is Apple's guidance for this issue class, and the codesign --verify --strict check reproduces the local half before the next submission

### HBR-1511

- crate: `hbr-dist`
- name: `notary_log_unreadable`
- message: the notarization log does not read: {detail}
- remediation: the notarization log is the JSON document the developerLogUrl serves; fetch a fresh URL (the log URL is valid only a few hours) and compare the payload against the documented log shape (the issues array with per-issue path, message, severity and doc URL)

### HBR-1512

- crate: `hbr-dist`
- name: `stapler_unavailable`
- message: the stapler delegation cannot run on this host: {detail}
- remediation: stapling delegates to the macOS stapler (xcrun stapler, Xcode's toolchain); run the staple and validate flow on a macOS host, or let the corpus lane carry it — the notary client, the log reader and the recorded-fixture replay run on every host

### HBR-1513

- crate: `hbr-dist`
- name: `stapler_failed`
- message: the stapler tool failed (exit {exit}): {detail}
- remediation: read the tool's own diagnostics in the detail (the stapler exits with sysexits codes: 65 invalid ticket data, 66 missing or invalid ticket, 77 revoked ticket), fix the bundle and staple again

### HBR-1514

- crate: `hbr-dist`
- name: `zip_source_invalid`
- message: the zip source tree is unreadable or the target unwritable: {detail}
- remediation: point the writer at a readable source tree and a writable .zip target; the walk records symlinks verbatim and never follows them, so no entry needs to resolve outside the tree

### HBR-1515

- crate: `hbr-dist`
- name: `zip_container_unreadable`
- message: the zip container does not read: {detail}
- remediation: the reader parses the stored-method containers hobereau writes (fixed timestamps, the tree's real modes); rebuild the archive with write_zip or point the reader at the container it produced

### HBR-1516

- crate: `hbr-dist`
- name: `pkg_source_invalid`
- message: the pkg payload tree is unreadable or the spec invalid: {detail}
- remediation: point the builder at a readable payload tree and a writable .pkg target; the walk records symlinks verbatim and never follows them, and the Distribution fields come from the PkgSpec, not the build host

### HBR-1517

- crate: `hbr-dist`
- name: `pkg_container_unreadable`
- message: the pkg container does not read: {detail}
- remediation: the readers parse the flat .pkg containers hobereau writes (the xar header, the stored zlib TOC, the stored gzip cpio payload, the mkbom-shaped Bom); rebuild the package with build_pkg or point the reader at the container it produced

### HBR-1518

- crate: `hbr-dist`
- name: `pkg_signature_failed`
- message: the pkg signature step failed: {detail}
- remediation: signing rides the hbr-sign CMS seam with a file-loaded identity (a PKCS#12 or PEM pair, no Keychain); check the identity loads and the Developer ID Installer certificate chain is complete, then re-sign

### HBR-1519

- crate: `hbr-dist`
- name: `dmg_source_invalid`
- message: the dmg source tree or digest record is unreadable: {detail}
- remediation: point the digest at a readable source tree (the walk records links, never follows them) and keep the <image>.hbr-digest.json sidecar next to the image the creation wrote

### HBR-1520

- crate: `hbr-dist`
- name: `dmg_digest_mismatch`
- message: the tree digest does not match the record: recorded {recorded}, computed {computed}
- remediation: the mounted image's contents changed since the creation recorded the digest; rebuild the image from a source tree you trust, or re-record the digest after verifying the change is intentional

### HBR-1521

- crate: `hbr-dist`
- name: `dmg_unavailable`
- message: the dmg delegation cannot run on this host: {detail}
- remediation: creating images delegates to the macOS hdiutil (Xcode's toolchain); run the create-and-record flow on a macOS host, or let the corpus lane carry it — the tree digest, the record sidecar and the comparison run on every host

### HBR-1522

- crate: `hbr-dist`
- name: `dmg_failed`
- message: the hdiutil tool failed (exit {exit}): {detail}
- remediation: read the tool's own diagnostics in the detail; hdiutil reports the failing stage (in-memory image creation, format conversion, encryption), fix the source tree or the image options and create again

### HBR-1523

- crate: `hbr-dist`
- name: `asc_upload_source_invalid`
- message: the upload source file or spec is invalid: {detail}
- remediation: the reservation declares the file's name, platform and byte size and the commit compares the received bytes against the declared size; check the spec's fileName and platform values and the bytes that ride the chunk PUTs

### HBR-1524

- crate: `hbr-dist`
- name: `asc_processing_error`
- message: App Store Connect reported a build-processing error (ASC code {code}): {description}
- remediation: the ASC error code is preserved in this message (A3); look the code up in Apple's build-upload documentation, fix what the description names in the bundle or the build, and upload a new build — the FAILED delivery state is terminal and never re-processes

### HBR-1525

- crate: `hbr-dist`
- name: `asc_upload_response_invalid`
- message: the App Store Connect upload response does not parse: {detail}
- remediation: the upload responses answer with the JSON:API envelopes the buildUploads and buildUploadFiles resources document (the reservation record, the file record with its uploadOperations, the delivery state with its errors array); verify the recorded fixture or the transport payload against those shapes before parsing

### HBR-1526

- crate: `hbr-dist`
- name: `asc_chunk_upload_failed`
- message: the chunk upload failed (chunk {index}, status {status})
- remediation: the presigned PUT for that part reported a non-2xx status; resume the upload — the journal records exactly the completed chunks, so the retry re-sends only the missing part (Apple: a part can be resent any time before the commit) — or restart with a fresh reservation if the URLs expired (the Expires timestamp in the upload URL)

### HBR-1527

- crate: `hbr-dist`
- name: `asc_transporter_unavailable`
- message: the iTMSTransporter delegation cannot run on this host: {detail}
- remediation: the legacy transporter is the macOS lane's fallback backend; run the upload on a macOS host with the tool installed, or use the asc-api backend whose chunked resumable flow runs on every host

### HBR-1528

- crate: `hbr-dist`
- name: `asc_transporter_failed`
- message: the iTMSTransporter tool failed (exit {exit}): {detail}
- remediation: read the tool's own diagnostics in the detail (the delegation prints the tool's log), fix what the transporter reports and upload again

### HBR-1529

- crate: `hbr-dist`
- name: `identity_source_unreadable`
- message: the pre-signature digest's input does not read: {detail}
- remediation: the digest reads the executable as a Mach-O and strips its embedded signature; point it at a complete executable image the linker produced, not a truncated or partially copied file

### HBR-1530

- crate: `hbr-dist`
- name: `ship_identity_mismatch`
- message: the Linux pre-signature digest {linux} differs from the macOS reference {macos}
- remediation: both hosts must build the same source with the same Swift version and SDK (the ADR-0031 matrix); a differing digest means the toolchains, the linkers or the inputs differ — compare the two build reports, align the versions, and ship the macOS reference build until they agree

### HBR-1531

- crate: `hbr-dist`
- name: `zip_entry_unsafe`
- message: the zip carries an unsafe entry: {detail}
- remediation: the container carries a traversal, absolute or symlink-escape entry and is refused before any extraction; check the archive's source — an honest container never carries these shapes

### HBR-1532

- crate: `hbr-dist`
- name: `ticket_unreadable`
- message: the stapled ticket does not read: {detail}
- remediation: staple the notarized bundle with xcrun stapler staple and keep its ticket at the documented Contents/CodeResources location; the reader refuses a missing, malformed or symlink-escaping ticket before trusting it

### HBR-1601

- crate: `hbr-device`
- name: `device_list_unreadable`
- message: the simctl device list does not read: {detail}
- remediation: the device list answers with the {devices: {runtime: [records]}} envelope `xcrun simctl list devices --json` emits (per-device udid, name, state, isAvailable, deviceTypeIdentifier); verify the recorded fixture or the tool output against that shape before resolving

### HBR-1602

- crate: `hbr-device`
- name: `device_unmatched`
- message: the destination spec matches no simulator device: {detail}
- remediation: list the available simulators (`simctl list devices`), align the destination's name, id and OS values with a device that exists and is available, or install the missing runtime

### HBR-1603

- crate: `hbr-device`
- name: `device_boot_failed`
- message: the simulator boot failed: {detail}
- remediation: read the tool's own diagnostics in the detail (bootstatus reports the failing state), free the CoreSimulator caches if the device stuck in Booting, and retry; the run only boots a device the resolution says is not already Booted

### HBR-1604

- crate: `hbr-device`
- name: `device_install_failed`
- message: the app install failed: {detail}
- remediation: the install rides `simctl install <udid> <app-path>`; check the app bundle exists, is built for the simulator platform and is signed the way the toolchain produced it, then retry

### HBR-1605

- crate: `hbr-device`
- name: `device_launch_failed`
- message: the app launch failed: {detail}
- remediation: read the tool's own diagnostics in the detail (launch reports the failing bundle or the missing binary), check the bundle identifier matches the installed app, then retry

### HBR-1606

- crate: `hbr-device`
- name: `device_stream_unreadable`
- message: the log stream does not read: {detail}
- remediation: each streamed line must be the JSON object `log stream --style json` emits (traceID, eventType, timestamp, eventMessage, messageType, category, processImagePath, pid); a line outside that shape refuses typed instead of being silently dropped

### HBR-1607

- crate: `hbr-device`
- name: `device_terminate_failed`
- message: the app terminate failed: {detail}
- remediation: read the tool's own diagnostics in the detail (terminate reports the failing bundle); the process may already be gone — rerun the terminate once and continue, the detach contract needs one clean terminate, not a loop

### HBR-1608

- crate: `hbr-device`
- name: `device_clone_failed`
- message: the device clone or delete failed: {detail}
- remediation: the parallel runs clone the resolved device (`simctl clone`) and delete their clones on exit (`simctl delete`); check the disk space and the CoreSimulator device limit, then retry — a leftover clone from a crashed run deletes by its udid

### HBR-1609

- crate: `hbr-device`
- name: `device_spec_invalid`
- message: the run spec is invalid: {detail}
- remediation: the destination must name a device (a name or an id) and the run must name the bundle identifier to launch; fill both before resolving

### HBR-1610

- crate: `hbr-device`
- name: `simctl_unavailable`
- message: the simctl delegation cannot run on this host: {detail}
- remediation: orchestrating simulators delegates to the macOS simctl (Xcode's toolchain); run the flow on a macOS host, or let the corpus lane carry it — the resolution, the log parser and the recorded-fixture replay run on every host

### HBR-1611

- crate: `hbr-device`
- name: `devicectl_output_unreadable`
- message: the devicectl output does not read: {detail}
- remediation: the devicectl `--json-output` file carries the {info: {outcome: ...}, result: ...} envelope (`xcrun devicectl list devices` puts the records under result.devices; install names result.installedApplications; launch names result.process); verify the recorded fixture or the tool output against that shape before using it

### HBR-1612

- crate: `hbr-device`
- name: `devicectl_failed`
- message: the devicectl verb failed: {detail}
- remediation: read the tool's own diagnostics in the detail (the envelope's info.outcome or the captured stderr); check the device is paired, unlocked and in developer mode, then retry

### HBR-1613

- crate: `hbr-device`
- name: `devicectl_unavailable`
- message: the devicectl delegation cannot run on this host: {detail}
- remediation: orchestrating physical devices delegates to the macOS devicectl (Xcode's toolchain); run the flow on a macOS host — the selection, the profile gate and the recorded-fixture replay run on every host

### HBR-1614

- crate: `hbr-device`
- name: `device_selection_ambiguous`
- message: the device selection is ambiguous: {detail}
- remediation: pass the device's UDID (the hardwareProperties.udid the list verb reports) or its ECID instead of the name — both are unique per device; the refusal's candidates name every match with its UDID so the intended one can be picked

### HBR-1615

- crate: `hbr-device`
- name: `device_selection_unmatched`
- message: the device selection matches no device: {detail}
- remediation: list the devices (`devicectl list devices`), align the selector's name, UDID or ECID with a record the list carries, and check the device is connected and paired to this host

### HBR-1616

- crate: `hbr-device`
- name: `profile_device_mismatch`
- message: the profile does not provision the device: profile {profile} does not list device {device}
- remediation: the install gate runs before any verb contacts the device; renew the provisioning profile with the device added (it rides the profile's ProvisionedDevices array), re-sign the build with the renewed profile, then retry

### HBR-1617

- crate: `hbr-device`
- name: `profile_unreadable`
- message: the provisioning profile does not read: {detail}
- remediation: the build's profile must be the signed .mobileprovision CMS wrapper (embedded.mobileprovision inside the .app); check the file the build produced carries the payload the profile reader parses

### HBR-1618

- crate: `hbr-device`
- name: `usbmuxd_link_failed`
- message: the usbmuxd link failed: {detail}
- remediation: check the usbmuxd daemon runs on its host socket (macOS or a Linux host with usbmuxd and a paired device) and the device is paired, or run the recorded protocol replay for the protocol behavior

### HBR-1619

- crate: `hbr-device`
- name: `install_proxy_failed`
- message: the device install failed: {detail}
- remediation: read the protocol's own error text in the detail (the installation_proxy Error status or the AFC status code); check the .ipa is signed for this device (the profile gate runs first) and the device has storage, then retry

### HBR-1620

- crate: `hbr-device`
- name: `stripped_without_dsym`
- message: the binary is stripped without a dSYM: {detail}
- remediation: the HM-48 dsym action writes the <binary>.dSYM bundle next to the build output; run it for this product (or pass its bundle path to the debug spec) before the debug launch — a stripped binary carries no symbol table for lldb to load

### HBR-1621

- crate: `hbr-device`
- name: `lldb_dap_unavailable`
- message: the lldb-dap delegation cannot run on this host: {detail}
- remediation: the DAP bridge delegates to the toolchain's lldb-dap binary; run the flow on a host whose toolchain carries it (Xcode's or LLVM's), or let the replay lane carry the protocol behavior — the init generation, the configuration merge and the recorded session replay run on every host

### HBR-1622

- crate: `hbr-device`
- name: `dap_frame_unreadable`
- message: the DAP session does not read: {detail}
- remediation: every DAP message frames as the base protocol does: a `Content-Length: N` header, an empty line, then the JSON body carrying a `type` (request, response or event); verify the peer's bytes against that shape before relaying

### HBR-1623

- crate: `hbr-device`
- name: `dap_handshake_invalid`
- message: the DAP handshake is invalid: {detail}
- remediation: initialization happens first: the client's initialize request must precede launch, and the debugger spawn rides the launch — replay the session from initialize when a client reconnects

### HBR-1624

- crate: `hbr-device`
- name: `vscode_document_invalid`
- message: the VS Code document does not validate: {detail}
- remediation: the generated launch.json/tasks.json must satisfy the schema shape (the required type/request/name trio on every configuration, the label/type pair on every task); fix the generator, not the output

### HBR-1625

- crate: `hbr-device`
- name: `xctrace_unavailable`
- message: the xctrace delegation cannot run on this host: {detail}
- remediation: profiling delegates to the macOS xctrace (Xcode's toolchain); run the recording on a macOS host — the argv planning, the template listing and the speedscope conversion run on every host

### HBR-1626

- crate: `hbr-device`
- name: `xctrace_verb_failed`
- message: the xctrace verb failed: {detail}
- remediation: read the tool's own diagnostics in the detail (xctrace names the failing verb and target); check the template against `xctrace list templates`, the device against `xctrace list devices`, and the trace path against the recording's output, then retry

### HBR-1627

- crate: `hbr-device`
- name: `xctrace_template_missing`
- message: the template is unknown: {detail}
- remediation: record with one of the templates the listing carries (the refusal names every available one); templates come from Instruments.app, installed .instrument packages and Application Support, and `xctrace list templates` is the authority on this host

### HBR-1628

- crate: `hbr-device`
- name: `trace_export_unreadable`
- message: the trace export does not read as the documented shape: {detail}
- remediation: the time-profile export carries one row per sample (sample-time in nanoseconds, the thread with its tid, the backtrace with the symbolicated frames or raw text-addresses); verify the --xpath selection returned the time-profile table rows before parsing

### HBR-1629

- crate: `hbr-device`
- name: `speedscope_profile_invalid`
- message: the speedscope profile does not validate: {detail}
- remediation: the profile must satisfy the speedscope file-format schema (the $schema marker, the shared frame pool every sample index points into, samples and weights of equal length, an end-value window not below the start); fix the converter, not the output

### HBR-1630

- crate: `hbr-device`
- name: `hot_reload_device_refused`
- message: hot reload is refused for device destinations: {detail}
- remediation: the prototype lane is simulator and macOS only (the spike's scope — the injected agent and the socket transport do not reach a physical device); run the same flow against a simulator destination, or rebuild without the debug-dylib layout for the device

### HBR-1631

- crate: `hbr-device`
- name: `hot_reload_release_refused`
- message: hot reload is refused for release configurations: {detail}
- remediation: the debug-dylib layout is the debug builds' shape (the setting defaults YES for unoptimized bundled targets — the optimized products stay one binary); reload in the Debug configuration or rename the configuration so it does not carry release semantics

### HBR-1632

- crate: `hbr-device`
- name: `hot_reload_protocol_invalid`
- message: the hot-reload protocol message does not read: {detail}
- remediation: the agent speaks hot-reload-v1 (every frame is a 4-byte big-endian length plus a UTF-8 JSON body whose first field is the integer protocol version; the version gate reads before any op or payload); rebuild the injected agent against the same protocol spelling the crate documents

### HBR-1633

- crate: `hbr-device`
- name: `hot_reload_agent_refused`
- message: the hot-reload agent refused the delivery: {detail}
- remediation: the injected agent answers the socket or refuses the delivery itself (an error reply carries the agent's own code and detail); check the agent process is running and listening on the socket the plan names, then retry the reload

### HBR-1634

- crate: `hbr-device`
- name: `hot_reload_recompile_failed`
- message: the replacement dylib recompile failed: {detail}
- remediation: the replacement dylib comes from the module compile plus the dylib link (the compile rides swift_compile_argv, the link rides the ld64 seam with the rpath install name); fix the compile or link error the detail carries before retrying the reload

### HBR-1701

- crate: `hbr-test`
- name: `test_xctestrun_unreadable`
- message: the .xctestrun document does not read: {detail}
- remediation: the document is a property list carrying `__xctestrun_metadata__` with FormatVersion and `TestConfigurations` (the xcodebuild.xctestrun(5) man page documents every key); verify the recorded fixture or the generator output against that shape before reading it further

### HBR-1702

- crate: `hbr-test`
- name: `test_xctestrun_invalid`
- message: the .xctestrun document is invalid: {detail}
- remediation: fill the mandatory keys the man page names (each configuration needs Name and TestTargets, each target needs BlueprintName and TestBundlePath, execution needs TestingEnvironmentVariables) and keep FormatVersion at the documented value

### HBR-1703

- crate: `hbr-test`
- name: `test_target_invalid`
- message: the test bundle target is invalid: {detail}
- remediation: give the target a module name, at least one source and a bundle name ending in .xctest, and declare the host executable for app-hosted tests before any build or run is planned

### HBR-1704

- crate: `hbr-test`
- name: `test_case_failed`
- message: the test case failed: {detail}
- remediation: read the failure location from the diagnostic (the message carries the case identifier and the file:line the runner reported), open the referenced file at that position and fix the failing assertion or the crash it observed

### HBR-1705

- crate: `hbr-test`
- name: `test_results_unreadable`
- message: the test results output does not read: {detail}
- remediation: the runner's output is the documented `Test Case` line set (Test Case '-[Target.Class method]' started/passed/failed/skipped with the failure block naming file and line); compare the recorded fixture with the tool output and replay against that shape

### HBR-1706

- crate: `hbr-test`
- name: `test_execution_unavailable`
- message: the test execution delegation cannot run on this host: {detail}
- remediation: xctest and xcodebuild live on the macOS lane (the simulator lane delegates through xcodebuild test-without-building); run the flow on a host that provides the tool or replay the recorded output through the scripted fake

### HBR-1707

- crate: `hbr-test`
- name: `test_execution_failed`
- message: the test execution failed (exit {exit}): {detail}
- remediation: read the tool's own diagnostics in the detail (the delegation captures the runner's stderr and stdout verbatim), fix what the runner reports and run the suite again

### HBR-1708

- crate: `hbr-test`
- name: `test_runner_assembly_failed`
- message: the UI test runner assembly failed: {detail}
- remediation: the runner assembles from the platform's XCTRunner.app (the executable, the Info.plist, the PlugIns and Frameworks directories); verify the source app provides every piece the assembly copies before embedding the test bundle

### HBR-1709

- crate: `hbr-test`
- name: `test_selection_conflict`
- message: the test selection is contradictory: {detail}
- remediation: remove the identifier from one of the two lists (an identifier may appear in OnlyTestIdentifiers or in SkipTestIdentifiers, never both) and regenerate the document

### HBR-1710

- crate: `hbr-test`
- name: `test_stream_version_unknown`
- message: the swift-testing stream version is unsupported: {detail}
- remediation: the ABI is versioned and this reader gates on it (0, 6.3, 6.4, 6.5 read today); pin the producer to a supported version with the --event-stream-version flag, or extend the gate when the schema document for the newer version ships

### HBR-1711

- crate: `hbr-test`
- name: `test_stream_unreadable`
- message: the swift-testing stream does not read: {detail}
- remediation: the stream is JSON Lines, one `{version, kind, payload}` envelope per line (the swift-testing Documentation/ABI/JSON.md schema); compare the failing line against that shape and replay the recorded fixture for the working form

### HBR-1712

- crate: `hbr-test`
- name: `test_shard_plan_invalid`
- message: the shard plan is invalid: {detail}
- remediation: plan N >= 1 shards with indices 0..N (every shard is one bucket of the deterministic test-id hash) and regenerate the plan before selecting

### HBR-1713

- crate: `hbr-test`
- name: `test_affected_graph_invalid`
- message: the affected selection's graph is invalid: {detail}
- remediation: declare every test target's actions in the build graph the caller passes (the planner's action ids, not new ids) and re-run the selection; the selection walks the graph, it never invents nodes

### HBR-1714

- crate: `hbr-test`
- name: `test_retry_policy_invalid`
- message: the retry policy is invalid: {detail}
- remediation: give the policy at least one attempt (attempts is the run count, one means no retry) before planning the run

### HBR-1715

- crate: `hbr-test`
- name: `test_time_limit_exceeded`
- message: the test case exceeded its declared time limit: {detail}
- remediation: read the observed duration from the diagnostic and either fix the case that overruns its manifest timeLimit or raise the declared budget; the declared limit is the runner's own enforcement contract, this diagnostic is the observation

### HBR-1716

- crate: `hbr-test`
- name: `test_coverage_export_unreadable`
- message: the coverage export does not read: {detail}
- remediation: the export is the llvm-cov JSON export shape (data[0].files with filename, segments and summary, data[0].functions and totals); replay the recorded fixture for the working form and check the llvm-cov version that produced the bytes

### HBR-1717

- crate: `hbr-test`
- name: `test_coverage_threshold_unmet`
- message: the coverage summary is below the policy threshold: {detail}
- remediation: read the observed percent from the diagnostic and either raise the covered lines by testing the uncovered regions or lower the policy floor; the floor is the gate the caller declared, this diagnostic is the observation

### HBR-1718

- crate: `hbr-test`
- name: `test_sanitizer_exclusion`
- message: the sanitizer combination is not supported: {detail}
- remediation: run the thread sanitizer alone (the compiler refuses the thread runtime beside another runtime the same way) and plan a second suite for the other sanitizer before running

### HBR-1719

- crate: `hbr-test`
- name: `test_sanitizer_sdk_unknown`
- message: the SDK does not name a sanitizer runtime component: {detail}
- remediation: spell the SDK the way the toolchain names it (macosx, iphoneos, iphonesimulator, appletvos, appletvsimulator, watchos, watchsimulator, xros, xrsimulator) so the clang-rt library component resolves

### HBR-1720

- crate: `hbr-test`
- name: `test_sanitizer_runtime_missing`
- message: the sanitizer runtime is missing from the toolchain: {detail}
- remediation: install the toolchain's compiler-rt runtimes (the embed refuses before any copy so a sanitizer build never links without its runtime) and re-plan against the toolchain that ships the library

### HBR-1721

- crate: `hbr-test`
- name: `test_diff_unreadable`
- message: the unified diff does not read: {detail}
- remediation: the diff is the git diff -U0 --no-color output (diff --git sections with @@ -l,c +l,c @@ hunk headers); replay the recorded fixture for the working form and check the base ref the diff was taken against

### HBR-1722

- crate: `hbr-test`
- name: `test_report_unreadable`
- message: the test report does not read: {detail}
- remediation: the report JSON is the hbr-test.report-v1 schema and the JUnit document carries the testsuites/testsuite/testcase shape with its counts attributes; replay the recorded fixtures for the working forms

### HBR-1723

- crate: `hbr-test`
- name: `test_history_unreadable`
- message: the test history does not read: {detail}
- remediation: the history is JSON Lines, one hbr-test.history-v1 record per line (suite, name, dur_ms); replay the recorded fixture for the working form and regenerate the file from the run lane if a line does not parse

### HBR-1724

- crate: `hbr-test`
- name: `test_xcresult_summary_unreadable`
- message: the xcresult summary does not read: {detail}
- remediation: the summary is the xcresulttool get test-results summary JSON (the bundled schema's mandatory keys: title, environmentDescription, topInsights, result, totalTestCount, passedTests, failedTests, skippedTests, expectedFailures, statistics, devicesAndConfigurations, testFailures); the interface changed across Xcode majors, so regenerate the summary with the recording tool and check its --version

### HBR-1801

- crate: `hbr-daemon`
- name: `daemon_protocol_mismatch`
- message: daemon protocol version mismatch: client {client_version}, server {server_version}
- remediation: stop the stale daemon and let the client restart it transparently

### HBR-1802

- crate: `hbr-daemon`
- name: `daemon_lock_held`
- message: another daemon instance holds the single-instance lock: {detail}
- remediation: use the running instance (status) or stop it before starting a new one

### HBR-1803

- crate: `hbr-daemon`
- name: `daemon_peer_refused`
- message: connection refused: peer uid {peer_uid} is not the daemon owner uid {owner_uid}
- remediation: connect as the user that owns the runtime directory

### HBR-1804

- crate: `hbr-daemon`
- name: `daemon_frame_invalid`
- message: protocol frame invalid: {detail}
- remediation: speak protocol v1: one length-prefixed frame per message within the size cap

### HBR-1805

- crate: `hbr-daemon`
- name: `daemon_spawn_failed`
- message: daemon spawn failed: {detail}
- remediation: run the build in-process; the client falls back automatically

### HBR-1806

- crate: `hbr-daemon`
- name: `daemon_build_host_failed`
- message: daemon build host failed: {detail}
- remediation: re-run the build in-process with the no-daemon flag

### HBR-1807

- crate: `hbr-daemon`
- name: `daemon_state_invalid`
- message: daemon warm state invalid: {detail}
- remediation: re-validate against disk; the state is only a cache

### HBR-1808

- crate: `hbr-daemon`
- name: `daemon_unavailable`
- message: daemon unavailable: {detail}
- remediation: check the runtime directory or run the build in-process

### HBR-1809

- crate: `hbr-daemon`
- name: `daemon_watch_overflow`
- message: watcher overflow or dropped events: a full stat revalidation is forced, never a stale build
- remediation: the watcher revalidates against disk automatically; no action needed unless the build is slow

### HBR-1810

- crate: `hbr-daemon`
- name: `daemon_watch_failed`
- message: watcher could not watch the repo: {detail}
- remediation: raise the kernel inotify watch limit, or run the build without --watch

### HBR-1901

- crate: `hbr-remote`
- name: `remote_backend_unreachable`
- message: the remote cache backend is unreachable: {detail}
- remediation: the cache degrades to local-only and journals one warning per outage, so the build continues without the remote tier; check the backend host and port in the configuration, restart or re-provision the server and rerun the build to restore remote hits

### HBR-1902

- crate: `hbr-remote`
- name: `remote_digest_mismatch`
- message: the fetched blob does not match its digest: {detail}
- remediation: the offending bytes were written under the quarantine directory and never entered the content store, and the build fell back to the local tier; rerun the build after the server operator has repaired or purged the poisoned entry

### HBR-1903

- crate: `hbr-remote`
- name: `remote_response_invalid`
- message: the remote cache backend sent an invalid response: {detail}
- remediation: the backend answered outside the documented protocol shape (status line, headers or body framing); compare the server version with the recorded protocol fixtures and correct the backend or proxy configuration before retrying

### HBR-1904

- crate: `hbr-remote`
- name: `remote_digest_map_invalid`
- message: the persisted digest mapping does not read: {detail}
- remediation: the mapping is advisory and every entry is recomputed on the next push or fetch, so remove the unreadable digest map from the cache directory and rerun the build to rebuild it

### HBR-1905

- crate: `hbr-remote`
- name: `remote_digest_negotiation_empty`
- message: the server advertised no digest function hobereau speaks: {detail}
- remediation: the client negotiates sha256 and blake3 only; configure the server to advertise one of those digest functions in its capabilities or point the configuration at a backend that does

### HBR-1906

- crate: `hbr-remote`
- name: `remote_store_failed`
- message: the local content store failed during a remote cache exchange: {detail}
- remediation: the facade fronts the real hbr-cas store (HM-10); check the cache directory permissions and free space, then re-issue the exchange

### HBR-1907

- crate: `hbr-remote`
- name: `remote_write_refused`
- message: the remote cache write was refused by the cache policy: {detail}
- remediation: no write request is issued in the refused mode or ref, so the build continues with local-only outcomes; raise the cache mode or add the branch to the write allow list when writes are wanted

### HBR-1908

- crate: `hbr-remote`
- name: `remote_writer_signature_invalid`
- message: the action-result writer signature does not verify: {detail}
- remediation: the entry is treated as untrusted under the enforcement policy; confirm the writer is registered in the trust store and its key matches the one that sealed the entry before re-uploading

### HBR-1909

- crate: `hbr-remote`
- name: `remote_poisoning_suspect`
- message: an action-result entry was ignored as a poisoning suspect: {detail}
- remediation: the entry never reached the local store and the build fell back to execution; inspect the shared cache for a compromised writer and rotate the writer keys before trusting the cache again

### HBR-1910

- crate: `hbr-remote`
- name: `remote_auth_invalid`
- message: the remote cache credential was refused: {detail}
- remediation: the exchange stopped before any metadata or blob left the host; renew the credential or the oidc grant, then re-issue the exchange

### HBR-1911

- crate: `hbr-remote`
- name: `remote_metadata_audit_failed`
- message: the uploaded metadata failed the audit: {detail}
- remediation: nothing was uploaded; strip the absolute paths, usernames or secrets from the metadata the build records, then re-issue the exchange

### HBR-1912

- crate: `hbr-remote`
- name: `remote_entry_foreign_namespace`
- message: the action-result entry names a foreign namespace: {detail}
- remediation: entries are only trusted inside the toolchain fingerprint namespace that sealed them; rebuild with the matching toolchain or re-seal the entry under the current namespace

### HBR-1913

- crate: `hbr-remote`
- name: `remote_exec_failed`
- message: the remote execution failed: {detail}
- remediation: the action produced no result and the caller sees the typed refusal (or the journaled fallback when the fallback policy is armed); check the executor's health and the action's resource requirements, then re-issue the action when a worker is available

### HBR-1914

- crate: `hbr-remote`
- name: `remote_fallback_local`
- message: the action fell back to local execution: {detail}
- remediation: the build continues on the local worker exactly as the fallback policy asked; inspect the journaled reason if the fallback was unexpected and re-issue the action once the remote executor is healthy

### HBR-1915

- crate: `hbr-remote`
- name: `remote_worker_unavailable`
- message: no remote worker advertises the fingerprints the action requires: {detail}
- remediation: a mismatching worker never selects the action; enroll a worker whose toolchain and SDK fingerprints match the action's platform properties, then re-issue the action

### HBR-1916

- crate: `hbr-remote`
- name: `worker_fingerprint_mismatch`
- message: the worker agent rejected the action: {detail}
- remediation: the worker agent never executes an action whose required platform properties disagree with its own advertised toolchain or SDK fingerprint; dispatch the action to a worker whose fingerprints match, or re-probe the pool after the toolchain moved

### HBR-1917

- crate: `hbr-remote`
- name: `worker_probe_failed`
- message: the worker agent could not fingerprint its host: {detail}
- remediation: the agent never enrolls with a guessed fingerprint; repair the toolchain or SDK tree the probe walks (permissions, missing files), then re-enroll the worker

### HBR-1918

- crate: `hbr-remote`
- name: `worker_sandbox_escape`
- message: the action names a path outside the worker sandbox: {detail}
- remediation: the action was refused before any sandbox existed and nothing executed; fix the action's working directory and output paths to be relative paths inside the input root, then re-issue the action

### HBR-1919

- crate: `hbr-remote`
- name: `worker_sandbox_failed`
- message: the ephemeral sandbox could not be created or removed: {detail}
- remediation: the worker's ephemeral-sandbox contract is broken (the leak gate would fail); check the sandbox root's permissions and free space, remove any leftover hbr-sandbox-* directory, then re-enroll the worker

### HBR-1920

- crate: `hbr-remote`
- name: `worker_image_recipe_invalid`
- message: the worker image's declared fingerprint manifest is invalid: {detail}
- remediation: the manifest is the image's identity contract and is parsed fail-closed; fix the schema stamp, sort the properties, or record a 64-hex digest, then re-run the image lane

### HBR-1921

- crate: `hbr-remote`
- name: `worker_image_fingerprint_mismatch`
- message: the worker image's probe fingerprint does not equal the declared one: {detail}
- remediation: a worker image never joins the pool on an undeclared fingerprint; rebuild the image from the reference recipe under the tools/worker-image directory, or update the declared manifest only when the pinned base or toolchain intentionally moved

### HBR-1922

- crate: `hbr-remote`
- name: `pool_worker_start_failed`
- message: the pool could not start a worker for the decided fingerprint: {detail}
- remediation: the pool never enrolls a worker with a guessed fingerprint and never leaves a half-started process behind; provision the fingerprint's worker-enrollment-record-v1 record in the pool spec (the nightly probe posts the records), or repair the worker binary's launch environment, then re-reconcile

### HBR-1923

- crate: `hbr-remote`
- name: `pool_worker_retire_failed`
- message: the pool could not retire a serving worker: {detail}
- remediation: the pool's leak contract requires every retired worker reaped; inspect the stuck process the diagnostic names, terminate it if needed, then re-reconcile so the pool state matches the autoscaler's target

### HBR-2001

- crate: `hbr-casproxy`
- name: `casproxy_version_unknown`
- message: the proxy rejected an unknown protocol version: {version}
- remediation: the proxy speaks the LLVM RemoteCacheProto v1 (ADR-0024); ensure the client and the proxy agree on the protocol version before retrying

### HBR-2002

- crate: `hbr-casproxy`
- name: `casproxy_frame_malformed`
- message: the proxy received a malformed frame: {detail}
- remediation: the frame must match a recorded KeyValueDB / CASDBService / SetSession shape (fixtures/casproxy/protocol-frames.yaml); re-record the fixture against the pinned toolchain at the T3 seam

### HBR-2003

- crate: `hbr-casproxy`
- name: `casproxy_store_failed`
- message: the proxy's backing store failed: {detail}
- remediation: the proxy fronts the real hbr-cas store (HM-10); check the cache directory permissions and free space, then re-issue the request

### HBR-2004

- crate: `hbr-casproxy`
- name: `casproxy_quota_exceeded`
- message: the proxy refused a put over the quota: {projected_bytes}/{max_bytes} bytes
- remediation: raise the proxy quota, run `hobereau cas gc` to reclaim unreachable content, or stop submitting new content; the proxy never silently drops a put it cannot admit

### HBR-2005

- crate: `hbr-casproxy`
- name: `casproxy_digest_mismatch`
- message: the uploaded blob does not hash to the digest it names: {detail}
- remediation: the blob was refused and never entered the content store; re-upload the blob under the digest its own bytes hash to, and check the uploading client's digest function configuration

### HBR-2007

- crate: `hbr-casproxy`
- name: `casproxy_write_unauthenticated`
- message: the server refused an unauthenticated write: {detail}
- remediation: present the configured bearer token in the Authorization header of every write request; reads stay open when tokens are required, only the write verbs are gated

### HBR-2008

- crate: `hbr-casproxy`
- name: `casproxy_token_invalid`
- message: the server refused the presented credential: {detail}
- remediation: check the credential against the token the server operator configured; the comparison is constant-time and the token never reaches a log line, so the refusal cannot leak which part matched

### HBR-2101

- crate: `hbr-bsp`
- name: `bsp_workspace_unsupported`
- message: the workspace root carries no importable project: {detail}
- remediation: open the server on a directory that carries a Package.swift or an .xcodeproj, or run `hobereau init` to scaffold one

### HBR-2102

- crate: `hbr-bsp`
- name: `bsp_target_unknown`
- message: the named build target is not in the workspace: {detail}
- remediation: refresh the target list with workspace/buildTargets and address one of the returned URIs

### HBR-2103

- crate: `hbr-bsp`
- name: `bsp_source_unknown`
- message: the file maps to no build target: {detail}
- remediation: check the file lives under a target's source root and matches a known source extension; the server maps files through the real importer's target table

### HBR-2104

- crate: `hbr-bsp`
- name: `bsp_options_plan_failed`
- message: the build settings synthesis failed: {detail}
- remediation: check the target's build settings and the file's target membership; the synthesis runs the real planning stack, so a planning refusal names the underlying diagnostic

### HBR-2105

- crate: `hbr-bsp`
- name: `bsp_protocol_invalid`
- message: the request is malformed: {detail}
- remediation: send the documented BSP method and parameter shapes; the server answers JSON-RPC 2.0 error objects with the registry code in the data field

### HBR-2106

- crate: `hbr-bsp`
- name: `bsp_discovery_write_failed`
- message: the discovery file write failed: {detail}
- remediation: check the workspace root is writable; the discovery files land through the atomic-write seam and never clobber a file a client owns

### HBR-2107

- crate: `hbr-bsp`
- name: `bsp_compdb_invalid`
- message: the compilation database is invalid: {detail}
- remediation: regenerate the database with the compdb export; every entry carries the directory, file and arguments keys and the arguments are the real factory output

### HBR-2108

- crate: `hbr-bsp`
- name: `bsp_journal_unreadable`
- message: the journal feed does not read: {detail}
- remediation: check the journal path; task progress folds schema-1 NDJSON journal lines through the real reader

### HBR-2109

- crate: `hbr-bsp`
- name: `bsp_replay_mismatch`
- message: the replay diverged from the recording: {detail}
- remediation: re-record the session against the current server, or refresh the fixture with the recording harness; a divergence names the first frame that differs

### HBR-2110

- crate: `hbr-bsp`
- name: `bsp_daemon_build_failed`
- message: the daemon-hosted build failed: {detail}
- remediation: start the daemon first (hobereau daemon start), or run the build directly with hobereau build; the compile request never fakes a run the daemon did not host

### HBR-2201

- crate: `hbr-plugin`
- name: `plugin_manifest_invalid`
- message: plugin declaration is invalid: {detail}
- remediation: fix the [plugins.*] table against the documented shape: one table per plugin with url, digest and capabilities, and one actions.<name> sub-table per action with capability, inputs and outputs

### HBR-2202

- crate: `hbr-plugin`
- name: `plugin_digest_mismatch`
- message: plugin {plugin} binary digest {actual} differs from the pinned digest {expected}
- remediation: re-pin the digest to the binary you audited with the plugin add command, or restore the audited binary; a changed digest means the bytes changed

### HBR-2203

- crate: `hbr-plugin`
- name: `plugin_protocol_version`
- message: plugin {plugin} speaks protocol version {plugin_version}; this build speaks version {host_version}
- remediation: rebuild the plugin against the protocol version this host speaks, or pin the plugin to a release that speaks it; the version rides the initialize handshake on every run

### HBR-2204

- crate: `hbr-plugin`
- name: `plugin_capability_ungranted`
- message: plugin {plugin} was invoked for capability {capability} but the declaration grants {declared}
- remediation: add the capability to the plugin's capabilities list in hobereau.toml, or remove the action that needs it; grants are the user-side trust decision

### HBR-2205

- crate: `hbr-plugin`
- name: `plugin_url_refused`
- message: plugin {plugin} url {url} is remote; hobereau never auto-downloads plugins
- remediation: download and audit the plugin yourself, place the binary in the worktree or point url at a file:// path, then pin its digest

### HBR-2206

- crate: `hbr-plugin`
- name: `plugin_output_invalid`
- message: plugin {plugin} output does not match the plugin protocol schema: {detail}
- remediation: check the plugin emits one JSON-RPC response object per invocation with result.outputs entries carrying only declared paths and a content or content_base64 field

### HBR-2207

- crate: `hbr-plugin`
- name: `plugin_run_failed`
- message: plugin {plugin} failed with exit {exit}: {detail}
- remediation: read the captured stdout and stderr of the run; run the plugin outside the build to see its full output

### HBR-2208

- crate: `hbr-plugin`
- name: `plugin_digest_required`
- message: plugin {plugin} declares no digest
- remediation: pin the plugin's digest with the plugin add command; a plugin without a pinned digest never runs

### HBR-2209

- crate: `hbr-plugin`
- name: `plugin_conformance_failed`
- message: plugin failed conformance check {check}: {detail}
- remediation: run the harness again after fixing the plugin; every check names the protocol exchange that failed

### HBR-2210

- crate: `hbr-plugin`
- name: `plugin_input_unreadable`
- message: declared input {path} of plugin {plugin} is unreadable: {detail}
- remediation: the declared input must exist when the action keys; check the action's inputs against the worktree

### HBR-2211

- crate: `hbr-plugin`
- name: `plugin_lint_source_unreadable`
- message: lint input {path} is unreadable: {detail}
- remediation: check the linted file exists under the worktree; the action keys on real content digests, so every linted path must read

### HBR-2212

- crate: `hbr-plugin`
- name: `plugin_lint_config_unreadable`
- message: lint config {path} is unreadable: {detail}
- remediation: check the lint config file exists under the worktree and reads; the config digest is a key input of every lint action

### HBR-2213

- crate: `hbr-plugin`
- name: `plugin_lint_tool_unresolved`
- message: lint tool binary is unreadable: {detail}
- remediation: resolve the lint tool to an existing binary before planning the action (toolchain probe or path lookup); the tool digest gates every spawn

### HBR-2214

- crate: `hbr-plugin`
- name: `plugin_lint_tool_run_failed`
- message: lint tool {tool} failed with exit {exit}: {detail}
- remediation: read the captured stderr of the run; run the tool outside the build to see its full output

### HBR-2215

- crate: `hbr-plugin`
- name: `plugin_lint_report_invalid`
- message: lint report from {tool} does not parse: {detail}
- remediation: check the reporter output against the tool's documented schema; an unknown severity or a malformed record refuses closed

### HBR-2216

- crate: `hbr-plugin`
- name: `plugin_lint_finding`
- message: lint finding from {tool}: {detail}
- remediation: fix the source location the finding labels; the message is parsed from the tool's reporter output with its span

### HBR-2217

- crate: `hbr-plugin`
- name: `plugin_lint_fmt_write_failed`
- message: fmt write for {path} failed: {detail}
- remediation: check the worktree file is writable and the formatter produced output; the corrected bytes land with the atomic write

### HBR-2218

- crate: `hbr-plugin`
- name: `plugin_lint_baseline_unreadable`
- message: lint baseline is unreadable: {detail}
- remediation: check the baseline document is warnings-baseline-v1 ndjson; refresh it from a green run with the render helper

### HBR-2219

- crate: `hbr-plugin`
- name: `plugin_lint_changed_files_refused`
- message: the changed-files consult refused: {detail}
- remediation: check the base ref exists in the worktree's git history; the consult runs git diff --name-only through the driver seam

### HBR-2301

- crate: `hbr-tui`
- name: `tui_journal_unreadable`
- message: the tui journal feed does not read: {detail}
- remediation: check the journal path; the dashboard replays schema-1 NDJSON journal lines (cache dirs keep them under journals/)

### HBR-2302

- crate: `hbr-tui`
- name: `tui_terminal_failed`
- message: the terminal session failed: {detail}
- remediation: run --progress plain (or --progress json|ninja) when no interactive terminal is available

### HBR-2303

- crate: `hbr-tui`
- name: `tui_attach_failed`
- message: the daemon attach failed: {detail}
- remediation: start the daemon first (hobereau daemon start), verify the socket directory, or replay a recorded journal with tui --replay <journal>

### HBR-2304

- crate: `hbr-tui`
- name: `tui_speed_invalid`
- message: the replay speed is not a positive number: {speed}
- remediation: pass a positive --speed multiplier, for example --speed 10 for a 10x replay

### HBR-2305

- crate: `hbr-tui`
- name: `tui_mode_invalid`
- message: the progress mode is unknown: {text}
- remediation: choose one of the documented modes: auto, tui, plain, json, ninja

### HBR-2306

- crate: `hbr-tui`
- name: `tui_tbd_index_unreadable`
- message: the SDK tbd export index does not read: {detail}
- remediation: check the recorded .tbd stub against the tapi-tbd-v3/v4 shape (install-name plus exports lists); the suggestions read the index, never download SDK content

### HBR-2307

- crate: `hbr-tui`
- name: `tui_baseline_unreadable`
- message: the warnings baseline does not read: {detail}
- remediation: regenerate the baseline with the ratchet's render (warnings-baseline-v1 NDJSON keys) and commit it; a stale baseline never blocks, only new warnings do

### HBR-2401

- crate: `hbr-mcp`
- name: `mcp_protocol_invalid`
- message: the MCP envelope is malformed: {detail}
- remediation: send the documented MCP methods over the newline-delimited JSON-RPC 2.0 stdio transport; the server answers JSON-RPC 2.0 error objects with the registry code in the data field

### HBR-2402

- crate: `hbr-mcp`
- name: `mcp_tool_denied`
- message: the write-capable tool {tool} is not enabled: {detail}
- remediation: add the tool name to the [mcp] allow list in .hobereau/mcp.toml; the server is read-only until a human edits the allow list

### HBR-2403

- crate: `hbr-mcp`
- name: `mcp_tool_unknown`
- message: the named tool is not served: {detail}
- remediation: list the served tools with tools/list; tool names are the stable strings the schemas golden pins

### HBR-2404

- crate: `hbr-mcp`
- name: `mcp_path_outside_root`
- message: the path escapes the workspace sandbox: {detail}
- remediation: pass a path inside the workspace root; the server resolves arguments against the root and never reads or writes outside it

### HBR-2405

- crate: `hbr-mcp`
- name: `mcp_journal_unreadable`
- message: the journal is unreadable: {detail}
- remediation: run a build first so the journal exists under <cache>/journals, or name a build id the directory carries

### HBR-2406

- crate: `hbr-mcp`
- name: `mcp_device_unavailable`
- message: no device or simulator answers: {detail}
- remediation: boot a simulator or connect a device first; the run and screenshot tools ride the real device seam and refuse typed when it is absent

### HBR-2407

- crate: `hbr-mcp`
- name: `mcp_build_launch_failed`
- message: the build failed to launch: {detail}
- remediation: check the workspace root and the resolved settings; the build rides the real pipeline and the failure names the underlying diagnostic

### HBR-2408

- crate: `hbr-mcp`
- name: `mcp_config_invalid`
- message: the MCP config is malformed: {detail}
- remediation: write .hobereau/mcp.toml as [mcp] allow = ["<tool-name>"]; the server fails closed on unparsable config rather than widening the write surface

### HBR-2409

- crate: `hbr-mcp`
- name: `mcp_params_invalid`
- message: the tool input is invalid: {detail}
- remediation: validate the arguments against the tool's declared inputSchema from tools/list; the server refuses schema-invalid input before it runs anything

### HBR-2410

- crate: `hbr-mcp`
- name: `mcp_resource_unknown`
- message: the named resource does not exist: {detail}
- remediation: list the served resources with resources/list; journal resources name a build id the journals directory carries

### HBR-2501

- crate: `hbr-xcodegen`
- name: `xcodegen_shape_refused`
- message: the project model is not in the generateable shape: {detail}
- remediation: check that every target file exists under the repo root and classifies the way Xcode's synchronized folders classify, and that the model carries no phase, dependency edge or platform the synchronized shape cannot represent; the report names every normalization that was applied

### HBR-2502

- crate: `hbr-xcodegen`
- name: `xcodegen_check_mismatch`
- message: generate --check found drift: {detail}
- remediation: re-run `hobereau generate` to rewrite the project from the current model, or inspect the named file before regenerating; Xcode rewrites generated projects on open and regeneration is the documented recovery

### HBR-2503

- crate: `hbr-xcodegen`
- name: `xcodegen_edit_refused`
- message: the pbxproj edit refused: {detail}
- remediation: check the named anchor exists in the document and carries a buildSettings dictionary; the editor splices only through anchors the lossless CST locates and never inserts a target or configuration list that is not there

### HBR-2504

- crate: `hbr-xcodegen`
- name: `xcodegen_identity_collision`
- message: two objects claim one deterministic object id: {detail}
- remediation: rename one of the colliding objects; the ids are BLAKE3 digests of each object's semantic identity, so a collision between distinct identities names a generator bug to report

### HBR-2505

- crate: `hbr-xcodegen`
- name: `xcodegen_compat_flag_refused`
- message: the xcodebuild shim refuses the flag {detail}
- remediation: drop the flag or use the documented hobereau equivalent; docs/XCODEBUILD-COMPAT.md lists every supported flag with its status and fixture, and the shim never ignores an option it cannot honor

### HBR-2506

- crate: `hbr-xcodegen`
- name: `xcodegen_compat_invocation_incomplete`
- message: the xcodebuild invocation is incomplete: {detail}
- remediation: give every flag its value in xcodebuild's `-flag value` shape and name an action (build, test, archive or clean) or a query surface (-list, -showBuildSettings); the shim never guesses a missing piece

### HBR-2507

- crate: `hbr-xcodegen`
- name: `xcodegen_compat_project_refused`
- message: the xcodebuild shim cannot lower the named project surface: {detail}
- remediation: point -project at an .xcodeproj generated from the manifest (`hobereau generate`) or at a directory that carries a hobereau.toml or Package.swift; a foreign project lowers through `hobereau import-report` first, never through the shim

### HBR-2601

- crate: `hbr-sdk`
- name: `sdk_xar_malformed`
- message: the archive's xar container is malformed: {detail}
- remediation: re-obtain the archive from the source the user supplied; the importer reads the xar table of contents as-is and never repairs a truncated or edited container

### HBR-2602

- crate: `hbr-sdk`
- name: `sdk_payload_encoding_unknown`
- message: the xip payload entry uses an encoding the importer does not decode: {encoding}
- remediation: the importer decodes the raw pbzx stream Apple's XIP packaging stores; an additionally encoded (gzip, bzip2 or base64) payload entry is not an Xcode XIP — verify the archive is a genuine Xcode.xip or SDK archive and re-run the import

### HBR-2603

- crate: `hbr-sdk`
- name: `sdk_payload_corrupt`
- message: the pbzx payload failed to decode: {detail}
- remediation: the payload chunks are independent xz streams; a failure mid-stream means the archive is truncated or corrupt — re-obtain the archive and re-run the import

### HBR-2604

- crate: `hbr-sdk`
- name: `sdk_cpio_malformed`
- message: the payload's cpio archive is malformed: {detail}
- remediation: the pbzx payload must decode to a newc-format cpio tree; a malformed entry stops the import rather than extracting a partial SDK — re-obtain the archive and re-run the import

### HBR-2605

- crate: `hbr-sdk`
- name: `sdk_import_refused`
- message: the archive is not an Xcode or SDK archive the importer accepts: {detail}
- remediation: supply the Xcode.xip, Xcode.app or SDK archive itself; the importer looks for the xar payload entry, decodes it and fingerprints the result — it never repairs, downloads or redistributes SDK content (ADR-0031)

### HBR-2606

- crate: `hbr-sdk`
- name: `sdk_pair_unsupported`
- message: the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}
- remediation: consult ADR-0031's supported (Swift, SDK) matrix: upgrade the toolchain or supply the SDK version the pair row names, or record a matrix pass with evidence before extending support

### HBR-2607

- crate: `hbr-sdk`
- name: `sdk_extract_failed`
- message: the SDK extraction failed to write the tree: {detail}
- remediation: check the cache root's permissions and free space; a failed extraction is removed before the fingerprinted directory is created, so the cache never holds a half-written SDK

### HBR-2608

- crate: `hbr-sdk`
- name: `sdk_cross_compile_failed`
- message: the cross-compile action failed: {detail}
- remediation: read the tool's stderr in the detail; the plan the lane executes is deterministic (ADR-0031), so a failing action means the toolchain or the SDK disagrees with the plan — fix the host lane, never patch the plan

### HBR-2609

- crate: `hbr-sdk`
- name: `sdk_swift_resource_dir_invalid`
- message: the Darwin Swift resource directory is not usable: {detail}
- remediation: supply the Xcode toolchain's usr/lib/swift directory (or an SE-0387 Swift SDK's Swift resources) that carries the target platform's support files under iphoneos, iphonesimulator or macosx; never point at the platform SDK itself

### HBR-2701

- crate: `hbr-bench`
- name: `ledger_invalid`
- message: bench ledger invalid at {path}: {detail}
- remediation: check that the ledger is newline-delimited JSON with one bench-ledger-v1 row per line; repair or truncate the damaged line, never rewrite recorded rows

### HBR-2702

- crate: `hbr-bench`
- name: `claim_unbacked`
- message: claim is not backed by a script and a ledger row: {claim}: {detail}
- remediation: record the measurement first (run the script named in the claim and append its ledger row), then cite both in the CLAIMS row; delete the claim if the number is not reproducible

### HBR-2703

- crate: `hbr-bench`
- name: `scenario_unscripted`
- message: scenario is not scripted: {scenario} at {path}: {detail}
- remediation: add the checked-in script under tools/bench/scenarios (one script per scenario) or drop the scenario from the matrix; a scenario that cannot be replayed from a clean checkout is not a claim

### HBR-2704

- crate: `hbr-bench`
- name: `stamp_missing`
- message: hardware row is missing a stamp: {claim} lacks {field}
- remediation: record the machine, OS, Xcode and toolchain stamps on every hardware row (hbr_bench::stamp::MachineStamp::probe); a number without a machine identity is not a claim

### HBR-2705

- crate: `hbr-bench`
- name: `baseline_missing`
- message: instruction baseline is missing an entry for {path}
- remediation: run `cargo xtask bench gate --update-baseline` on a clean checkout of the main commit and commit the refreshed bench/baselines file; the gate never invents a baseline

### HBR-2706

- crate: `hbr-bench`
- name: `instruction_regression`
- message: instruction count regressed: {path} {observed} vs baseline {baseline} (+{delta_pct:.1}% > {threshold_pct:.1}% threshold)
- remediation: profile the regression against the baseline commit before merging; if the toolchain changed, re-baseline on the clean main commit with `cargo xtask bench gate --update-baseline` and record the bump

### HBR-2707

- crate: `hbr-bench`
- name: `runner_unavailable`
- message: measurement runner unavailable: {tool}: {detail}
- remediation: run the gate on Linux CI where the deterministic measurement runner is installed, or install the tool locally; this host never fabricates a stand-in measurement

### HBR-2708

- crate: `hbr-bench`
- name: `slo_invalid`
- message: SLO budget file invalid at {path}: {detail}
- remediation: fix bench/slo.toml against the bench-slo-v1 schema: one unique id per budget, a positive finite budget, a tolerance in 0..=100, a known metric and a named pinned runner; the gate never guesses a malformed budget

### HBR-2709

- crate: `hbr-bench`
- name: `slo_budget_exceeded`
- message: SLO budget exceeded: {id} {observed} vs budget {budget} (+{delta_pct:.1}% > {tolerance_pct:.1}% tolerance)
- remediation: profile the regression against the recorded row before merging; if the host or toolchain changed, re-record the row on the pinned runner and raise the budget deliberately in bench/slo.toml with the re-run as evidence

### HBR-2710

- crate: `hbr-bench`
- name: `slo_unmeasured`
- message: no SLO budget covers claim {claim}: {detail}
- remediation: add the budget to bench/slo.toml with its recorded ledger row, or drop the claim; a bisect without a budget has no ceiling to bisect against

### HBR-2711

- crate: `hbr-bench`
- name: `slo_runner_mismatch`
- message: SLO budget {id} has no ledger row on the pinned runner {runner}: {detail}
- remediation: record the claim on the pinned runner named in bench/slo.toml; a row from another machine never satisfies the budget

### HBR-2712

- crate: `hbr-bench`
- name: `slo_samples_insufficient`
- message: SLO budget {id} needs at least {minimum} samples: {claim} recorded {observed}
- remediation: re-run the recording script until the noise policy's sample count is met; a thin sample set cannot separate signal from noise, so the gate refuses instead of passing

### HBR-2713

- crate: `hbr-bench`
- name: `bisect_series_invalid`
- message: bisect series invalid: {claim}: {detail}
- remediation: record at least two commits with unique ids in file order and a monotone crossing (a non-monotone series has no well-defined bisect); the linear verifier's disagreement is the evidence

### HBR-2714

- crate: `hbr-bench`
- name: `speedup_unpinned`
- message: published speedup is not backed by a pinned-hardware ledger row: {claim}: {detail}
- remediation: record the speedup on the pinned runner named in bench/slo.toml and cite its ledger row (a `(ledger: <claim>)` citation for prose, the ledger cell for CLAIMS), or delete the published number

### HBR-2801

- crate: `hbr-trust`
- name: `script_denied`
- message: script {phase} is denied by default; set {setting} to a permissive mode to enable it
- remediation: set scripts.mode = "declared" in hobereau.toml to run scripts sandboxed with their declared inputs and outputs, or scripts.mode = "trusted" to allowlist individual scripts by digest; deny stays the fail-closed default

### HBR-2802

- crate: `hbr-trust`
- name: `script_violation`
- message: sandboxed script {phase} violated the sandbox: {detail}
- remediation: declare the accessed path in the phase's inputPaths or outputPaths so the sandbox allows it; check the captured stderr for the denied path

### HBR-2803

- crate: `hbr-trust`
- name: `script_failed`
- message: script {phase} failed (exit {exit}): {detail}
- remediation: read the captured stdout and stderr of the run; fix the script or mark the failing tool inputs as declared

### HBR-2804

- crate: `hbr-trust`
- name: `script_replay_failed`
- message: cached script outputs could not be replayed: {detail}
- remediation: the action cache entry is unusable; rerun the phase so it re-executes and re-records its outputs

### HBR-2805

- crate: `hbr-trust`
- name: `trust_store_corrupt`
- message: trust store is corrupt: {detail}
- remediation: fix or delete the trust store file; trusted entries are keyed by script digest and are re-added by trusting the script again

### HBR-2806

- crate: `hbr-trust`
- name: `profile_refused`
- message: sandbox profile refused: {detail}
- remediation: declared inputs and outputs must be repo-relative paths inside the worktree; expand .xcfilelist files into explicit inputPaths and outputPaths or use trusted mode

### HBR-2807

- crate: `hbr-trust`
- name: `trust_mode_invalid`
- message: scripts.mode value {value} is not one of deny|declared|trusted
- remediation: set scripts.mode to deny, declared or trusted in hobereau.toml

### HBR-2808

- crate: `hbr-trust`
- name: `script_input_unreadable`
- message: declared input {path} of script {phase} is unreadable: {detail}
- remediation: the declared input must exist when the phase runs; check the phase's inputPaths against the worktree

### HBR-2901

- crate: `hbr-import`
- name: `swift_plugin_target`
- message: package target {target} declares a plugin ({capability})
- remediation: run the plugin's tool manually before the build, or drop the plugin target until HM-53 lands

### HBR-2902

- crate: `hbr-import`
- name: `non_macos_platform`
- message: platform {platform} is outside the phase-1 macOS platform model
- remediation: target macos only until HM-66 expands the platform model to the iOS family

### HBR-2903

- crate: `hbr-import`
- name: `asset_catalog`
- message: asset catalog {path} requires actool
- remediation: precompile the asset catalog with actool outside hobereau and reference the compiled output until HM-73 lands

### HBR-2904

- crate: `hbr-import`
- name: `signing_settings`
- message: signing setting {key} is set but identity signing is unimplemented
- remediation: build unsigned or seal ad-hoc until HM-85 lands, then move the signing settings into the [signing] manifest table

### HBR-2905

- crate: `hbr-import`
- name: `no_project`
- message: no SwiftPM package, Xcode project or workspace found at {root}
- remediation: run the command in a directory holding a Package.swift, an .xcodeproj or an .xcworkspace

### HBR-2906

- crate: `hbr-import`
- name: `input_unreadable`
- message: project input unreadable during import analysis: {detail}
- remediation: check that the detected project files exist and are readable; parser diagnostics carry the owning importer's code

### HBR-2907

- crate: `hbr-import`
- name: `storyboard_xib`
- message: storyboard or xib {path} requires ibtool
- remediation: precompile the storyboard or xib with ibtool outside hobereau and reference the compiled output until HM-75 lands

### HBR-2908

- crate: `hbr-import`
- name: `yaml_construct_unsupported`
- message: project.yml carries a YAML construct outside the supported subset: {detail}
- remediation: rewrite the construct with plain block mappings and sequences; anchors, aliases, tags, block scalars, document separators and tab indentation are refused

### HBR-2909

- crate: `hbr-import`
- name: `xcodegen_key_unsupported`
- message: project.yml key {key} is outside the lowered XcodeGen subset
- remediation: drop the key or lower it manually; the lowered set is name, options, settings and targets with their documented members

### HBR-2910

- crate: `hbr-import`
- name: `xcodegen_target_invalid`
- message: XcodeGen target cannot lower: {detail}
- remediation: map the target to one of the supported types or import the generated project instead of the manifest

### HBR-2911

- crate: `hbr-import`
- name: `carthage_xcframework_invalid`
- message: Carthage xcframework cannot lower: {detail}
- remediation: rebuild the framework with carthage build or drop it from the import

### HBR-2912

- crate: `hbr-import`
- name: `tuist_detected`
- message: Tuist manifest {path} detected; import the project tuist generates
- remediation: run tuist generate and point hobereau at the generated .xcodeproj; hobereau does not read the Tuist manifest

### HBR-3001

- crate: `hbr-pbxproj`
- name: `parse_depth_limit`
- message: document nesting exceeds the {limit}-level parse limit
- remediation: raise ParseLimits::max_depth if the document is meant to nest this deep, or flatten the object graph

### HBR-3002

- crate: `hbr-pbxproj`
- name: `parse_size_limit`
- message: input of {actual} bytes exceeds the {limit}-byte parse limit
- remediation: raise ParseLimits::max_size if the document is meant to be this large, or split the project into referenced sub-documents

### HBR-3101

- crate: `hbr-compile`
- name: `macro_package_untrusted`
- message: macro package {package} is not trusted
- remediation: add the package name to the [macros] trusted list in hobereau.toml; macro targets are deny-by-default and fail closed without the trust setting

### HBR-3102

- crate: `hbr-compile`
- name: `multi_platform_plan_invalid`
- message: multi-platform compile plan is invalid: {detail}
- remediation: check the target's platforms list and the planner's per-platform build-dir derivation; a multi-platform target plans one compile plan per supported platform with distinct build dirs (HM-71 A2)

### HBR-3201

- crate: `hbr-model`
- name: `platform_arch_unsupported`
- message: the {arch} architecture is not supported on {platform}: {detail}
- remediation: pick an architecture the destination admits (see SUPPORTED archs per platform) or drop the arch from ARCHS; unsupported combinations refuse typed, never as a late link failure

### HBR-3202

- crate: `hbr-model`
- name: `destination_environment_unsupported`
- message: destination environment is unsupported: {detail}
- remediation: use an environment the platform admits (macOS and Catalyst have no simulator; watchOS/visionOS/iOS/tvOS carry device and simulator)

### HBR-3203

- crate: `hbr-model`
- name: `unknown_arch`
- message: unknown architecture: {detail}
- remediation: use one of arm64, arm64e, x86_64 or arm64_32; unknown architectures fail closed, never a silent skip

### HBR-3204

- crate: `hbr-model`
- name: `product_type_unsupported`
- message: unsupported product type: {detail}
- remediation: hobereau builds no kernel extensions (kext) or DriverKit drivers (dext) — the A.1 non-goals and the HM-70 FENCE; drop the target from the workspace or keep it building with the Apple toolchain

### HBR-3205

- crate: `hbr-model`
- name: `credential_mode_refused`
- message: credential file mode is permissive: {origin} carries mode {mode}
- remediation: restrict the credential file to the owner only (chmod 0600 on the named file) and re-run; group, other and executable bits refuse the read

### HBR-3206

- crate: `hbr-model`
- name: `credential_source_unreadable`
- message: credential source is unreadable: {origin}: {detail}
- remediation: create the credential source and make it readable by the owner only; file sources must exist with mode 0600

### HBR-3207

- crate: `hbr-model`
- name: `scale_target_unknown`
- message: requested target is unknown: {detail}
- remediation: request a target the manifest declares; list the declared targets with `hobereau list`

