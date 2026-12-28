//! @generated from crates/hbr-diag/registry.toml — do not edit by hand.
//! Regenerate with `cargo xtask codegen`; the drift test in
//! `crates/hbr-diag/tests/diag.rs` pins this file to the registry
//! (HM-06 A1: adding a code requires editing only the registry).

/// `HBR-0001` message template.
pub const DIAG_REGISTRY_INVALID: u16 = 1;
/// The message template of `HBR-0001` from the registry.
pub const DIAG_REGISTRY_INVALID_MESSAGE: &str = "diagnostic registry is invalid: {detail}";

/// `HBR-0002` message template.
pub const DIAG_CODE_INVALID: u16 = 2;
/// The message template of `HBR-0002` from the registry.
pub const DIAG_CODE_INVALID_MESSAGE: &str = "diagnostic code is invalid: {detail}";

/// `HBR-0003` message template.
pub const FS_INVALID_TOKEN: u16 = 3;
/// The message template of `HBR-0003` from the registry.
pub const FS_INVALID_TOKEN_MESSAGE: &str = "path token is not repo-relative: {token}";

/// `HBR-0004` message template.
pub const FS_STAT: u16 = 4;
/// The message template of `HBR-0004` from the registry.
pub const FS_STAT_MESSAGE: &str = "file metadata unavailable: {path}";

/// `HBR-0005` message template.
pub const FS_HASH: u16 = 5;
/// The message template of `HBR-0005` from the registry.
pub const FS_HASH_MESSAGE: &str = "hashing failed: {path}";

/// `HBR-0006` message template.
pub const FS_ATOMIC_WRITE: u16 = 6;
/// The message template of `HBR-0006` from the registry.
pub const FS_ATOMIC_WRITE_MESSAGE: &str = "atomic write failed: {path}";

/// `HBR-0007` message template.
pub const FS_WALK: u16 = 7;
/// The message template of `HBR-0007` from the registry.
pub const FS_WALK_MESSAGE: &str = "sorted walk failed: {root}";

/// `HBR-0008` message template.
pub const FS_COPY: u16 = 8;
/// The message template of `HBR-0008` from the registry.
pub const FS_COPY_MESSAGE: &str = "reflink copy failed: {src} -> {dst}";

/// `HBR-0009` message template.
pub const FS_INVALID_DIGEST: u16 = 9;
/// The message template of `HBR-0009` from the registry.
pub const FS_INVALID_DIGEST_MESSAGE: &str = "digest is not 64 lowercase hex characters: {input}";

/// `HBR-0010` message template.
pub const FS_CACHE_CORRUPT: u16 = 10;
/// The message template of `HBR-0010` from the registry.
pub const FS_CACHE_CORRUPT_MESSAGE: &str = "stat cache file is corrupt: {path}";

/// `HBR-0011` message template.
pub const FS_CACHE_VERSION: u16 = 11;
/// The message template of `HBR-0011` from the registry.
pub const FS_CACHE_VERSION_MESSAGE: &str = "stat cache file version unsupported: {detail}";

/// `HBR-0012` message template.
pub const FS_TOKEN_COLLISION: u16 = 12;
/// The message template of `HBR-0012` from the registry.
pub const FS_TOKEN_COLLISION_MESSAGE: &str =
    "path token collides on a case-insensitive volume: {existing} vs {new}";

/// `HBR-0013` message template.
pub const FS_SYMLINK_POLICY: u16 = 13;
/// The message template of `HBR-0013` from the registry.
pub const FS_SYMLINK_POLICY_MESSAGE: &str =
    "symlink is not allowed by the policy: {link}: {detail}";

/// `HBR-0014` message template.
pub const FS_HARDLINK: u16 = 14;
/// The message template of `HBR-0014` from the registry.
pub const FS_HARDLINK_MESSAGE: &str = "hard link failed: {src} -> {dst}";

/// `HBR-0015` message template.
pub const FS_TREE_COPY: u16 = 15;
/// The message template of `HBR-0015` from the registry.
pub const FS_TREE_COPY_MESSAGE: &str = "tree copy failed: {root}";

/// `HBR-0016` message template.
pub const DIAG_COMPILER_LINE_UNREADABLE: u16 = 16;
/// The message template of `HBR-0016` from the registry.
pub const DIAG_COMPILER_LINE_UNREADABLE_MESSAGE: &str =
    "compiler output line {line_no} does not read as a known diagnostic shape: {detail}";

/// `HBR-0017` message template.
pub const DIAG_COMPILER_DIAGNOSTIC: u16 = 17;
/// The message template of `HBR-0017` from the registry.
pub const DIAG_COMPILER_DIAGNOSTIC_MESSAGE: &str = "{message}";

/// `HBR-0101` message template.
pub const CAS_KEY_INVALID: u16 = 101;
/// The message template of `HBR-0101` from the registry.
pub const CAS_KEY_INVALID_MESSAGE: &str = "action key is invalid: {detail}";

/// `HBR-0102` message template.
pub const CAS_KEY_ABSOLUTE_PATH: u16 = 102;
/// The message template of `HBR-0102` from the registry.
pub const CAS_KEY_ABSOLUTE_PATH_MESSAGE: &str =
    "action key input contains an absolute path outside the worktree root: {path}";

/// `HBR-0103` message template.
pub const CAS_WRITE: u16 = 103;
/// The message template of `HBR-0103` from the registry.
pub const CAS_WRITE_MESSAGE: &str = "CAS write failed: {path}";

/// `HBR-0104` message template.
pub const CAS_READ: u16 = 104;
/// The message template of `HBR-0104` from the registry.
pub const CAS_READ_MESSAGE: &str = "CAS read failed: {path}";

/// `HBR-0105` message template.
pub const CAS_CONTENT_MISMATCH: u16 = 105;
/// The message template of `HBR-0105` from the registry.
pub const CAS_CONTENT_MISMATCH_MESSAGE: &str = "CAS content mismatch: {key}";

/// `HBR-0106` message template.
pub const CAS_METADATA: u16 = 106;
/// The message template of `HBR-0106` from the registry.
pub const CAS_METADATA_MESSAGE: &str = "CAS metadata unavailable: {path}";

/// `HBR-0107` message template.
pub const CAS_GC: u16 = 107;
/// The message template of `HBR-0107` from the registry.
pub const CAS_GC_MESSAGE: &str = "CAS garbage collection failed: {path}";

/// `HBR-0108` message template.
pub const CAS_CLONE_OUT: u16 = 108;
/// The message template of `HBR-0108` from the registry.
pub const CAS_CLONE_OUT_MESSAGE: &str = "CAS clone-out failed: {key} -> {dst}";

/// `HBR-0109` message template.
pub const CAS_VERIFY_MISMATCH: u16 = 109;
/// The message template of `HBR-0109` from the registry.
pub const CAS_VERIFY_MISMATCH_MESSAGE: &str =
    "CAS blob failed verification and was quarantined: {digest}";

/// `HBR-0110` message template.
pub const CAS_MANIFEST_INVALID: u16 = 110;
/// The message template of `HBR-0110` from the registry.
pub const CAS_MANIFEST_INVALID_MESSAGE: &str = "action cache manifest is invalid: {path}";

/// `HBR-0111` message template.
pub const CAS_REPLAY: u16 = 111;
/// The message template of `HBR-0111` from the registry.
pub const CAS_REPLAY_MESSAGE: &str = "CAS manifest replay failed: {path}";

/// `HBR-0201` message template.
pub const GRAPH_INVALID: u16 = 201;
/// The message template of `HBR-0201` from the registry.
pub const GRAPH_INVALID_MESSAGE: &str = "action graph is invalid: {detail}";

/// `HBR-0202` message template.
pub const GRAPH_CYCLE: u16 = 202;
/// The message template of `HBR-0202` from the registry.
pub const GRAPH_CYCLE_MESSAGE: &str = "action graph has a dependency cycle: {cycle}";

/// `HBR-0203` message template.
pub const GRAPH_JOURNAL_WRITE: u16 = 203;
/// The message template of `HBR-0203` from the registry.
pub const GRAPH_JOURNAL_WRITE_MESSAGE: &str = "journal write failed: {path}";

/// `HBR-0204` message template.
pub const GRAPH_ACTION_PANICKED: u16 = 204;
/// The message template of `HBR-0204` from the registry.
pub const GRAPH_ACTION_PANICKED_MESSAGE: &str = "action panicked: {action_id}";

/// `HBR-0205` message template.
pub const GRAPH_OUTPUT_CONFLICT: u16 = 205;
/// The message template of `HBR-0205` from the registry.
pub const GRAPH_OUTPUT_CONFLICT_MESSAGE: &str = "two actions declare the same output: {detail}";

/// `HBR-0206` message template.
pub const GRAPH_JOBSERVER_IO: u16 = 206;
/// The message template of `HBR-0206` from the registry.
pub const GRAPH_JOBSERVER_IO_MESSAGE: &str = "jobserver token pipe failed: {detail}";

/// `HBR-0207` message template.
pub const GRAPH_SCRATCH_IO: u16 = 207;
/// The message template of `HBR-0207` from the registry.
pub const GRAPH_SCRATCH_IO_MESSAGE: &str = "scratch directory io failed: {detail}";

/// `HBR-0208` message template.
pub const GRAPH_DEPFILE_INVALID: u16 = 208;
/// The message template of `HBR-0208` from the registry.
pub const GRAPH_DEPFILE_INVALID_MESSAGE: &str = "depfile is invalid: {detail}";

/// `HBR-0209` message template.
pub const GRAPH_DEPFILE_PATH_UNKEYABLE: u16 = 209;
/// The message template of `HBR-0209` from the registry.
pub const GRAPH_DEPFILE_PATH_UNKEYABLE_MESSAGE: &str = "depfile path is not keyable: {path}";

/// `HBR-0210` message template.
pub const GRAPH_MANIFEST_IO: u16 = 210;
/// The message template of `HBR-0210` from the registry.
pub const GRAPH_MANIFEST_IO_MESSAGE: &str = "discovered-input manifest io failed: {detail}";

/// `HBR-0211` message template.
pub const GRAPH_STATE_INVALID: u16 = 211;
/// The message template of `HBR-0211` from the registry.
pub const GRAPH_STATE_INVALID_MESSAGE: &str =
    "action-record state is invalid and was discarded: {detail}";

/// `HBR-0212` message template.
pub const GRAPH_STATE_IO: u16 = 212;
/// The message template of `HBR-0212` from the registry.
pub const GRAPH_STATE_IO_MESSAGE: &str = "action-record state io failed: {detail}";

/// `HBR-0213` message template.
pub const GRAPH_RESOURCE_OVERWEIGHT: u16 = 213;
/// The message template of `HBR-0213` from the registry.
pub const GRAPH_RESOURCE_OVERWEIGHT_MESSAGE: &str =
    "action weight exceeds the resource pool: {detail}";

/// `HBR-0214` message template.
pub const GRAPH_SIM_FAULT_INJECTED: u16 = 214;
/// The message template of `HBR-0214` from the registry.
pub const GRAPH_SIM_FAULT_INJECTED_MESSAGE: &str = "chaos fault injected: {detail}";

/// `HBR-0215` message template.
pub const GRAPH_SIM_INVARIANT_VIOLATED: u16 = 215;
/// The message template of `HBR-0215` from the registry.
pub const GRAPH_SIM_INVARIANT_VIOLATED_MESSAGE: &str = "chaos invariant violated: {detail}";

/// `HBR-0216` message template.
pub const GRAPH_SIM_REPLAY_MISMATCH: u16 = 216;
/// The message template of `HBR-0216` from the registry.
pub const GRAPH_SIM_REPLAY_MISMATCH_MESSAGE: &str = "chaos seed does not replay: {detail}";

/// `HBR-0217` message template.
pub const GRAPH_SIM_SCHEDULE_INVALID: u16 = 217;
/// The message template of `HBR-0217` from the registry.
pub const GRAPH_SIM_SCHEDULE_INVALID_MESSAGE: &str = "chaos schedule is invalid: {detail}";

/// `HBR-0301` message template.
pub const FIXTURES_NO_SCRIPTED_RESPONSE: u16 = 301;
/// The message template of `HBR-0301` from the registry.
pub const FIXTURES_NO_SCRIPTED_RESPONSE_MESSAGE: &str =
    "fake driver has no scripted response for argv: {argv}";

/// `HBR-0302` message template.
pub const FIXTURES_INPUT_INVALID: u16 = 302;
/// The message template of `HBR-0302` from the registry.
pub const FIXTURES_INPUT_INVALID_MESSAGE: &str = "fixture builder input is invalid: {detail}";

/// `HBR-0303` message template.
pub const FIXTURES_GOLDEN_MISMATCH: u16 = 303;
/// The message template of `HBR-0303` from the registry.
pub const FIXTURES_GOLDEN_MISMATCH_MESSAGE: &str = "golden mismatch: {path}";

/// `HBR-0304` message template.
pub const FIXTURES_GOLDEN_IO: u16 = 304;
/// The message template of `HBR-0304` from the registry.
pub const FIXTURES_GOLDEN_IO_MESSAGE: &str = "golden harness I/O failed: {path}";

/// `HBR-0305` message template.
pub const TOOLCHAIN_PROBE: u16 = 305;
/// The message template of `HBR-0305` from the registry.
pub const TOOLCHAIN_PROBE_MESSAGE: &str = "toolchain probe failed: {detail}";

/// `HBR-0306` message template.
pub const TOOLCHAIN_TOOL_UNAVAILABLE: u16 = 306;
/// The message template of `HBR-0306` from the registry.
pub const TOOLCHAIN_TOOL_UNAVAILABLE_MESSAGE: &str = "required tool is unavailable: {tool}";

/// `HBR-0307` message template.
pub const TOOLCHAIN_SDK_NOT_FOUND: u16 = 307;
/// The message template of `HBR-0307` from the registry.
pub const TOOLCHAIN_SDK_NOT_FOUND_MESSAGE: &str = "macOS SDK not found under {root}";

/// `HBR-0308` message template.
pub const TOOLCHAIN_FINGERPRINT: u16 = 308;
/// The message template of `HBR-0308` from the registry.
pub const TOOLCHAIN_FINGERPRINT_MESSAGE: &str = "toolchain fingerprint failed: {path}";

/// `HBR-0309` message template.
pub const TOOLCHAIN_SDK_SETTINGS_INVALID: u16 = 309;
/// The message template of `HBR-0309` from the registry.
pub const TOOLCHAIN_SDK_SETTINGS_INVALID_MESSAGE: &str =
    "SDK settings are missing or invalid: {root}";

/// `HBR-0310` message template.
pub const TOOLCHAIN_LICENSE_NOT_ACCEPTED: u16 = 310;
/// The message template of `HBR-0310` from the registry.
pub const TOOLCHAIN_LICENSE_NOT_ACCEPTED_MESSAGE: &str =
    "the Xcode license is not accepted: {detail}";

/// `HBR-0311` message template.
pub const TOOLCHAIN_FIRST_LAUNCH_INCOMPLETE: u16 = 311;
/// The message template of `HBR-0311` from the registry.
pub const TOOLCHAIN_FIRST_LAUNCH_INCOMPLETE_MESSAGE: &str =
    "first-launch components are not installed: {detail}";

/// `HBR-0312` message template.
pub const TOOLCHAIN_DISK_SPACE_LOW: u16 = 312;
/// The message template of `HBR-0312` from the registry.
pub const TOOLCHAIN_DISK_SPACE_LOW_MESSAGE: &str =
    "free disk space {free} is below the required {required}";

/// `HBR-0313` message template.
pub const TOOLCHAIN_CACHE_DIR_UNWRITABLE: u16 = 313;
/// The message template of `HBR-0313` from the registry.
pub const TOOLCHAIN_CACHE_DIR_UNWRITABLE_MESSAGE: &str = "cache dir is not writable: {path}";

/// `HBR-0314` message template.
pub const TOOLCHAIN_SDK_UNRESOLVED: u16 = 314;
/// The message template of `HBR-0314` from the registry.
pub const TOOLCHAIN_SDK_UNRESOLVED_MESSAGE: &str =
    "SDKROOT=auto resolved no SDK for {platform} under {developer_dir}";

/// `HBR-0315` message template.
pub const TOOLCHAIN_METAL_TOOLCHAIN_MISSING: u16 = 315;
/// The message template of `HBR-0315` from the registry.
pub const TOOLCHAIN_METAL_TOOLCHAIN_MISSING_MESSAGE: &str =
    "the Metal toolchain component is not installed: {detail}";

/// `HBR-0316` message template.
pub const TOOLCHAIN_KEYCHAIN_CLI_MISSING: u16 = 316;
/// The message template of `HBR-0316` from the registry.
pub const TOOLCHAIN_KEYCHAIN_CLI_MISSING_MESSAGE: &str =
    "the macOS security CLI is unavailable: {detail}";

/// `HBR-0317` message template.
pub const TOOLCHAIN_LINUX_SDK_PAIR_UNSUPPORTED: u16 = 317;
/// The message template of `HBR-0317` from the registry.
pub const TOOLCHAIN_LINUX_SDK_PAIR_UNSUPPORTED_MESSAGE: &str =
    "the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}";

/// `HBR-0318` message template.
pub const TOOLCHAIN_LINUX_SDK_LANE_INCOMPLETE: u16 = 318;
/// The message template of `HBR-0318` from the registry.
pub const TOOLCHAIN_LINUX_SDK_LANE_INCOMPLETE_MESSAGE: &str =
    "the Linux host lane is incomplete: {detail}";

/// `HBR-0319` message template.
pub const TOOLCHAIN_XCODE_VERSION_OUTSIDE_RANGE: u16 = 319;
/// The message template of `HBR-0319` from the registry.
pub const TOOLCHAIN_XCODE_VERSION_OUTSIDE_RANGE_MESSAGE: &str =
    "the Xcode version is outside the validated range: {detail}";

/// `HBR-0401` message template.
pub const MODEL_MANIFEST_INVALID: u16 = 401;
/// The message template of `HBR-0401` from the registry.
pub const MODEL_MANIFEST_INVALID_MESSAGE: &str = "manifest is invalid: {detail}";

/// `HBR-0402` message template.
pub const MODEL_SETTINGS_EXPANSION: u16 = 402;
/// The message template of `HBR-0402` from the registry.
pub const MODEL_SETTINGS_EXPANSION_MESSAGE: &str = "settings expansion failed: {detail}";

/// `HBR-0403` message template.
pub const MODEL_PRODUCT_TYPE_UNKNOWN: u16 = 403;
/// The message template of `HBR-0403` from the registry.
pub const MODEL_PRODUCT_TYPE_UNKNOWN_MESSAGE: &str = "unknown product type: {detail}";

/// `HBR-0404` message template.
pub const MODEL_PLATFORM_UNKNOWN: u16 = 404;
/// The message template of `HBR-0404` from the registry.
pub const MODEL_PLATFORM_UNKNOWN_MESSAGE: &str = "unknown platform: {detail}";

/// `HBR-0405` message template.
pub const PBXPROJ_PARSE: u16 = 405;
/// The message template of `HBR-0405` from the registry.
pub const PBXPROJ_PARSE_MESSAGE: &str = "OpenStep parse error: {detail}";

/// `HBR-0406` message template.
pub const PBXPROJ_DOCUMENT_INVALID: u16 = 406;
/// The message template of `HBR-0406` from the registry.
pub const PBXPROJ_DOCUMENT_INVALID_MESSAGE: &str = "pbxproj document is invalid: {detail}";

/// `HBR-0407` message template.
pub const PBXPROJ_OBJECT_INVALID: u16 = 407;
/// The message template of `HBR-0407` from the registry.
pub const PBXPROJ_OBJECT_INVALID_MESSAGE: &str = "pbxproj object is invalid: {detail}";

/// `HBR-0408` message template.
pub const PBXPROJ_PRODUCT_TYPE_UNSUPPORTED: u16 = 408;
/// The message template of `HBR-0408` from the registry.
pub const PBXPROJ_PRODUCT_TYPE_UNSUPPORTED_MESSAGE: &str = "unsupported product type: {detail}";

/// `HBR-0409` message template.
pub const MODEL_DEPENDENCY_CYCLE: u16 = 409;
/// The message template of `HBR-0409` from the registry.
pub const MODEL_DEPENDENCY_CYCLE_MESSAGE: &str = "target dependency cycle: {path}";

/// `HBR-0410` message template.
pub const MODEL_DUPLICATE_NAME: u16 = 410;
/// The message template of `HBR-0410` from the registry.
pub const MODEL_DUPLICATE_NAME_MESSAGE: &str = "duplicate name: {detail}";

/// `HBR-0411` message template.
pub const MODEL_SOURCES_MISSING: u16 = 411;
/// The message template of `HBR-0411` from the registry.
pub const MODEL_SOURCES_MISSING_MESSAGE: &str = "target has no sources: {target}";

/// `HBR-0412` message template.
pub const MODEL_DEPENDENCY_UNKNOWN: u16 = 412;
/// The message template of `HBR-0412` from the registry.
pub const MODEL_DEPENDENCY_UNKNOWN_MESSAGE: &str =
    "unknown target dependency: {target} depends on {dependency}";

/// `HBR-0413` message template.
pub const MODEL_SETTINGS_MODIFIER_UNKNOWN: u16 = 413;
/// The message template of `HBR-0413` from the registry.
pub const MODEL_SETTINGS_MODIFIER_UNKNOWN_MESSAGE: &str = "unknown settings modifier: {detail}";

/// `HBR-0414` message template.
pub const MODEL_SETTINGS_CYCLE: u16 = 414;
/// The message template of `HBR-0414` from the registry.
pub const MODEL_SETTINGS_CYCLE_MESSAGE: &str = "settings expansion cycle: {path}";

/// `HBR-0415` message template.
pub const MODEL_SETTINGS_CONDITION_INVALID: u16 = 415;
/// The message template of `HBR-0415` from the registry.
pub const MODEL_SETTINGS_CONDITION_INVALID_MESSAGE: &str =
    "conditional setting is invalid: {detail}";

/// `HBR-0416` message template.
pub const MODEL_CONFIG_UNKNOWN_KEY: u16 = 416;
/// The message template of `HBR-0416` from the registry.
pub const MODEL_CONFIG_UNKNOWN_KEY_MESSAGE: &str = "unknown config key: {detail}";

/// `HBR-0417` message template.
pub const MODEL_CONFIG_INVALID_VALUE: u16 = 417;
/// The message template of `HBR-0417` from the registry.
pub const MODEL_CONFIG_INVALID_VALUE_MESSAGE: &str = "config value is invalid: {detail}";

/// `HBR-0418` message template.
pub const MODEL_CONFIG_SCHEMA_VERSION_UNSUPPORTED: u16 = 418;
/// The message template of `HBR-0418` from the registry.
pub const MODEL_CONFIG_SCHEMA_VERSION_UNSUPPORTED_MESSAGE: &str =
    "config schema version is unsupported: {detail}";

/// `HBR-0419` message template.
pub const MODEL_SCRIPT_UNTRUSTED: u16 = 419;
/// The message template of `HBR-0419` from the registry.
pub const MODEL_SCRIPT_UNTRUSTED_MESSAGE: &str = "script is not trusted: {detail}";

/// `HBR-0420` message template.
pub const PBXPROJ_LEGACY_TARGET_REJECTED: u16 = 420;
/// The message template of `HBR-0420` from the registry.
pub const PBXPROJ_LEGACY_TARGET_REJECTED_MESSAGE: &str = "legacy target rejected: {detail}";

/// `HBR-0421` message template.
pub const PBXPROJ_SOURCE_TREE_UNRESOLVABLE: u16 = 421;
/// The message template of `HBR-0421` from the registry.
pub const PBXPROJ_SOURCE_TREE_UNRESOLVABLE_MESSAGE: &str = "sourceTree is unresolvable: {detail}";

/// `HBR-0422` message template.
pub const PBXPROJ_PACKAGE_REQUIREMENT_INVALID: u16 = 422;
/// The message template of `HBR-0422` from the registry.
pub const PBXPROJ_PACKAGE_REQUIREMENT_INVALID_MESSAGE: &str =
    "package requirement is invalid: {detail}";

/// `HBR-0423` message template.
pub const PBXPROJ_CONTAINER_PROXY_UNRESOLVABLE: u16 = 423;
/// The message template of `HBR-0423` from the registry.
pub const PBXPROJ_CONTAINER_PROXY_UNRESOLVABLE_MESSAGE: &str =
    "container proxy is unresolvable: {detail}";

/// `HBR-0424` message template.
pub const PBXPROJ_FILESYSTEM_LOWERING_UNAVAILABLE: u16 = 424;
/// The message template of `HBR-0424` from the registry.
pub const PBXPROJ_FILESYSTEM_LOWERING_UNAVAILABLE_MESSAGE: &str =
    "filesystem-backed lowering failed: {detail}";

/// `HBR-0425` message template.
pub const PBXPROJ_OBJECT_VERSION_UNMAPPED: u16 = 425;
/// The message template of `HBR-0425` from the registry.
pub const PBXPROJ_OBJECT_VERSION_UNMAPPED_MESSAGE: &str = "objectVersion is unmapped: {detail}";

/// `HBR-0426` message template.
pub const PBXPROJ_COPY_DESTINATION_UNKNOWN: u16 = 426;
/// The message template of `HBR-0426` from the registry.
pub const PBXPROJ_COPY_DESTINATION_UNKNOWN_MESSAGE: &str =
    "copy-files destination is unknown: {detail}";

/// `HBR-0427` message template.
pub const PBXPROJ_LINK_FLAG_REFUSED: u16 = 427;
/// The message template of `HBR-0427` from the registry.
pub const PBXPROJ_LINK_FLAG_REFUSED_MESSAGE: &str = "linker flag is refused: {detail}";

/// `HBR-0428` message template.
pub const PBXPROJ_PHASE_UNSUPPORTED: u16 = 428;
/// The message template of `HBR-0428` from the registry.
pub const PBXPROJ_PHASE_UNSUPPORTED_MESSAGE: &str = "build phase is unsupported: {detail}";

/// `HBR-0429` message template.
pub const PBXPROJ_SCHEME_ENTRY_UNKNOWN: u16 = 429;
/// The message template of `HBR-0429` from the registry.
pub const PBXPROJ_SCHEME_ENTRY_UNKNOWN_MESSAGE: &str = "scheme entry is unknown: {detail}";

/// `HBR-0430` message template.
pub const PBXPROJ_SCHEME_ORDER_CYCLE: u16 = 430;
/// The message template of `HBR-0430` from the registry.
pub const PBXPROJ_SCHEME_ORDER_CYCLE_MESSAGE: &str = "scheme build order cycle: {detail}";

/// `HBR-0431` message template.
pub const PBXPROJ_WORKSPACE_DOCUMENT_INVALID: u16 = 431;
/// The message template of `HBR-0431` from the registry.
pub const PBXPROJ_WORKSPACE_DOCUMENT_INVALID_MESSAGE: &str =
    "workspace document is invalid: {detail}";

/// `HBR-0432` message template.
pub const PBXPROJ_WORKSPACE_LOCATION_UNRESOLVABLE: u16 = 432;
/// The message template of `HBR-0432` from the registry.
pub const PBXPROJ_WORKSPACE_LOCATION_UNRESOLVABLE_MESSAGE: &str =
    "workspace location is unresolvable: {detail}";

/// `HBR-0433` message template.
pub const PBXPROJ_SCHEME_DOCUMENT_INVALID: u16 = 433;
/// The message template of `HBR-0433` from the registry.
pub const PBXPROJ_SCHEME_DOCUMENT_INVALID_MESSAGE: &str = "scheme document is invalid: {detail}";

/// `HBR-0434` message template.
pub const PBXPROJ_SCHEME_OBJECT_INVALID: u16 = 434;
/// The message template of `HBR-0434` from the registry.
pub const PBXPROJ_SCHEME_OBJECT_INVALID_MESSAGE: &str = "scheme object is invalid: {detail}";

/// `HBR-0435` message template.
pub const PBXPROJ_DESTINATION_KEY_UNKNOWN: u16 = 435;
/// The message template of `HBR-0435` from the registry.
pub const PBXPROJ_DESTINATION_KEY_UNKNOWN_MESSAGE: &str = "destination key is unknown: {detail}";

/// `HBR-0436` message template.
pub const PBXPROJ_DESTINATION_VALUE_INVALID: u16 = 436;
/// The message template of `HBR-0436` from the registry.
pub const PBXPROJ_DESTINATION_VALUE_INVALID_MESSAGE: &str =
    "destination value is invalid: {detail}";

/// `HBR-0501` message template.
pub const SWIFTPM_MANIFEST_UNREADABLE: u16 = 501;
/// The message template of `HBR-0501` from the registry.
pub const SWIFTPM_MANIFEST_UNREADABLE_MESSAGE: &str = "Package.swift could not be read: {detail}";

/// `HBR-0502` message template.
pub const SWIFTPM_DEPENDENCY_UNPINNED: u16 = 502;
/// The message template of `HBR-0502` from the registry.
pub const SWIFTPM_DEPENDENCY_UNPINNED_MESSAGE: &str = "unpinned remote dependency: {detail}";

/// `HBR-0503` message template.
pub const SWIFTPM_RESOLVED_INVALID: u16 = 503;
/// The message template of `HBR-0503` from the registry.
pub const SWIFTPM_RESOLVED_INVALID_MESSAGE: &str = "Package.resolved is invalid: {detail}";

/// `HBR-0504` message template.
pub const SWIFTPM_DUMP_FAILED: u16 = 504;
/// The message template of `HBR-0504` from the registry.
pub const SWIFTPM_DUMP_FAILED_MESSAGE: &str = "dump-package failed: {detail}";

/// `HBR-0505` message template.
pub const SWIFTPM_DUMP_OUTPUT_INVALID: u16 = 505;
/// The message template of `HBR-0505` from the registry.
pub const SWIFTPM_DUMP_OUTPUT_INVALID_MESSAGE: &str = "dump-package output is invalid: {detail}";

/// `HBR-0506` message template.
pub const SWIFTPM_TARGET_GRAPH_INVALID: u16 = 506;
/// The message template of `HBR-0506` from the registry.
pub const SWIFTPM_TARGET_GRAPH_INVALID_MESSAGE: &str = "package target graph is invalid: {detail}";

/// `HBR-0507` message template.
pub const SWIFTPM_MANIFEST_OUTSIDE_SUBSET: u16 = 507;
/// The message template of `HBR-0507` from the registry.
pub const SWIFTPM_MANIFEST_OUTSIDE_SUBSET_MESSAGE: &str =
    "Package.swift is outside the declarative subset: {construct} at {span}: {detail}";

/// `HBR-0508` message template.
pub const SWIFTPM_RESOLVE_DEPENDENCY_UNPINNED: u16 = 508;
/// The message template of `HBR-0508` from the registry.
pub const SWIFTPM_RESOLVE_DEPENDENCY_UNPINNED_MESSAGE: &str = "dependency is not pinned: {detail}";

/// `HBR-0509` message template.
pub const SWIFTPM_REGISTRY_PIN_UNSUPPORTED: u16 = 509;
/// The message template of `HBR-0509` from the registry.
pub const SWIFTPM_REGISTRY_PIN_UNSUPPORTED_MESSAGE: &str =
    "registry-backed pin is unsupported: {detail}";

/// `HBR-0510` message template.
pub const SWIFTPM_FETCH_FAILED: u16 = 510;
/// The message template of `HBR-0510` from the registry.
pub const SWIFTPM_FETCH_FAILED_MESSAGE: &str = "dependency fetch failed: {detail}";

/// `HBR-0511` message template.
pub const SWIFTPM_CHECKOUT_REVISION_MISMATCH: u16 = 511;
/// The message template of `HBR-0511` from the registry.
pub const SWIFTPM_CHECKOUT_REVISION_MISMATCH_MESSAGE: &str =
    "checkout revision does not match the pin: {detail}";

/// `HBR-0512` message template.
pub const SWIFTPM_ORIGIN_HASH_MISMATCH: u16 = 512;
/// The message template of `HBR-0512` from the registry.
pub const SWIFTPM_ORIGIN_HASH_MISMATCH_MESSAGE: &str =
    "Package.resolved origin hash does not match the manifest: {detail}";

/// `HBR-0513` message template.
pub const SWIFTPM_SOURCE_DISCOVERY_FAILED: u16 = 513;
/// The message template of `HBR-0513` from the registry.
pub const SWIFTPM_SOURCE_DISCOVERY_FAILED_MESSAGE: &str = "source discovery failed: {detail}";

/// `HBR-0514` message template.
pub const SWIFTPM_TOOLS_VERSION_GATE: u16 = 514;
/// The message template of `HBR-0514` from the registry.
pub const SWIFTPM_TOOLS_VERSION_GATE_MESSAGE: &str =
    "settings member is newer than the declared tools version: {detail}";

/// `HBR-0515` message template.
pub const SWIFTPM_SETTINGS_MEMBER_UNSUPPORTED: u16 = 515;
/// The message template of `HBR-0515` from the registry.
pub const SWIFTPM_SETTINGS_MEMBER_UNSUPPORTED_MESSAGE: &str =
    "settings member is outside the phase-1 mapping: {detail}";

/// `HBR-0516` message template.
pub const SWIFTPM_RESOURCE_RULE_DUPLICATE: u16 = 516;
/// The message template of `HBR-0516` from the registry.
pub const SWIFTPM_RESOURCE_RULE_DUPLICATE_MESSAGE: &str = "duplicate resource rule: {detail}";

/// `HBR-0517` message template.
pub const SWIFTPM_BINARY_CHECKSUM_MISMATCH: u16 = 517;
/// The message template of `HBR-0517` from the registry.
pub const SWIFTPM_BINARY_CHECKSUM_MISMATCH_MESSAGE: &str =
    "binary target checksum mismatch: {detail}";

/// `HBR-0518` message template.
pub const SWIFTPM_BINARY_ARTIFACT_INVALID: u16 = 518;
/// The message template of `HBR-0518` from the registry.
pub const SWIFTPM_BINARY_ARTIFACT_INVALID_MESSAGE: &str =
    "binary target artifact is invalid: {detail}";

/// `HBR-0519` message template.
pub const SWIFTPM_XCFRAMEWORK_PLIST_INVALID: u16 = 519;
/// The message template of `HBR-0519` from the registry.
pub const SWIFTPM_XCFRAMEWORK_PLIST_INVALID_MESSAGE: &str =
    "XCFramework Info.plist is invalid: {detail}";

/// `HBR-0520` message template.
pub const SWIFTPM_XCFRAMEWORK_SLICE_MISSING: u16 = 520;
/// The message template of `HBR-0520` from the registry.
pub const SWIFTPM_XCFRAMEWORK_SLICE_MISSING_MESSAGE: &str =
    "no XCFramework slice matches the destination: {detail}";

/// `HBR-0521` message template.
pub const SWIFTPM_TRAIT_DECL_INVALID: u16 = 521;
/// The message template of `HBR-0521` from the registry.
pub const SWIFTPM_TRAIT_DECL_INVALID_MESSAGE: &str =
    "package traits declaration is invalid: {detail}";

/// `HBR-0522` message template.
pub const SWIFTPM_TRAIT_CYCLE: u16 = 522;
/// The message template of `HBR-0522` from the registry.
pub const SWIFTPM_TRAIT_CYCLE_MESSAGE: &str = "package trait graph has a cycle: {detail}";

/// `HBR-0523` message template.
pub const SWIFTPM_RESOLUTION_CONFLICT: u16 = 523;
/// The message template of `HBR-0523` from the registry.
pub const SWIFTPM_RESOLUTION_CONFLICT_MESSAGE: &str =
    "version resolution found a conflict: {detail}";

/// `HBR-0524` message template.
pub const SWIFTPM_RESOLVE_REQUIREMENT_INVALID: u16 = 524;
/// The message template of `HBR-0524` from the registry.
pub const SWIFTPM_RESOLVE_REQUIREMENT_INVALID_MESSAGE: &str =
    "version requirement is invalid: {detail}";

/// `HBR-0525` message template.
pub const SWIFTPM_RESOLVE_CONFIG_INVALID: u16 = 525;
/// The message template of `HBR-0525` from the registry.
pub const SWIFTPM_RESOLVE_CONFIG_INVALID_MESSAGE: &str =
    "resolve configuration is invalid: {detail}";

/// `HBR-0526` message template.
pub const SWIFTPM_PLUGIN_API_UNSUPPORTED: u16 = 526;
/// The message template of `HBR-0526` from the registry.
pub const SWIFTPM_PLUGIN_API_UNSUPPORTED_MESSAGE: &str =
    "plugin API version {version} is unsupported: this build speaks versions 1..={max}";

/// `HBR-0527` message template.
pub const SWIFTPM_PLUGIN_OUTPUT_INVALID: u16 = 527;
/// The message template of `HBR-0527` from the registry.
pub const SWIFTPM_PLUGIN_OUTPUT_INVALID_MESSAGE: &str =
    "plugin output does not match the protocol schema: {detail}";

/// `HBR-0528` message template.
pub const SWIFTPM_PLUGIN_RUN_FAILED: u16 = 528;
/// The message template of `HBR-0528` from the registry.
pub const SWIFTPM_PLUGIN_RUN_FAILED_MESSAGE: &str =
    "plugin {plugin} failed with exit {exit}: {detail}";

/// `HBR-0529` message template.
pub const SWIFTPM_BINARY_ARTIFACT_LAYOUT_UNSUPPORTED: u16 = 529;
/// The message template of `HBR-0529` from the registry.
pub const SWIFTPM_BINARY_ARTIFACT_LAYOUT_UNSUPPORTED_MESSAGE: &str =
    "binary artifact layout is unsupported: {detail}";

/// `HBR-0601` message template.
pub const COMPILE_INPUT_UNREADABLE: u16 = 601;
/// The message template of `HBR-0601` from the registry.
pub const COMPILE_INPUT_UNREADABLE_MESSAGE: &str = "compile input could not be read: {path}";

/// `HBR-0602` message template.
pub const COMPILE_DEPFILE_INVALID: u16 = 602;
/// The message template of `HBR-0602` from the registry.
pub const COMPILE_DEPFILE_INVALID_MESSAGE: &str = "dependency file is invalid: {detail}";

/// `HBR-0603` message template.
pub const COMPILE_DEP_OUTSIDE_ROOT: u16 = 603;
/// The message template of `HBR-0603` from the registry.
pub const COMPILE_DEP_OUTSIDE_ROOT_MESSAGE: &str =
    "dependency path is outside the worktree root: {path}";

/// `HBR-0604` message template.
pub const COMPILE_SCAN_OUTPUT_INVALID: u16 = 604;
/// The message template of `HBR-0604` from the registry.
pub const COMPILE_SCAN_OUTPUT_INVALID_MESSAGE: &str =
    "scan-dependencies output is invalid: {detail}";

/// `HBR-0605` message template.
pub const COMPILE_SCAN_CYCLE: u16 = 605;
/// The message template of `HBR-0605` from the registry.
pub const COMPILE_SCAN_CYCLE_MESSAGE: &str = "module scan graph has a dependency cycle: {cycle}";

/// `HBR-0606` message template.
pub const COMPILE_TOOL_FAILED: u16 = 606;
/// The message template of `HBR-0606` from the registry.
pub const COMPILE_TOOL_FAILED_MESSAGE: &str = "compile tool invocation failed: {detail}";

/// `HBR-0607` message template.
pub const COMPILE_OUTPUT_UNREADABLE: u16 = 607;
/// The message template of `HBR-0607` from the registry.
pub const COMPILE_OUTPUT_UNREADABLE_MESSAGE: &str =
    "compile output is missing or unreadable: {path}";

/// `HBR-0608` message template.
pub const COMPILE_KEY_UNBUILDABLE: u16 = 608;
/// The message template of `HBR-0608` from the registry.
pub const COMPILE_KEY_UNBUILDABLE_MESSAGE: &str = "compile action key could not be built: {detail}";

/// `HBR-0609` message template.
pub const COMPILE_SOURCE_TYPE_UNSUPPORTED: u16 = 609;
/// The message template of `HBR-0609` from the registry.
pub const COMPILE_SOURCE_TYPE_UNSUPPORTED_MESSAGE: &str = "source file type is unsupported: {path}";

/// `HBR-0610` message template.
pub const COMPILE_SETTING_UNRESOLVED: u16 = 610;
/// The message template of `HBR-0610` from the registry.
pub const COMPILE_SETTING_UNRESOLVED_MESSAGE: &str = "build setting failed to expand: {setting}";

/// `HBR-0611` message template.
pub const COMPILE_TOOL_DIAGNOSTIC: u16 = 611;
/// The message template of `HBR-0611` from the registry.
pub const COMPILE_TOOL_DIAGNOSTIC_MESSAGE: &str = "the compile tool emitted a diagnostic: {detail}";

/// `HBR-0612` message template.
pub const COMPILE_SWIFT_SETTING_INVALID: u16 = 612;
/// The message template of `HBR-0612` from the registry.
pub const COMPILE_SWIFT_SETTING_INVALID_MESSAGE: &str =
    "swift build setting carries an unknown value: {setting}={value}";

/// `HBR-0613` message template.
pub const COMPILE_MODULE_PRODUCT_INVALID: u16 = 613;
/// The message template of `HBR-0613` from the registry.
pub const COMPILE_MODULE_PRODUCT_INVALID_MESSAGE: &str =
    "module product bundle is invalid: {detail}";

/// `HBR-0614` message template.
pub const COMPILE_MODULE_BUILDER_KIND_UNSUPPORTED: u16 = 614;
/// The message template of `HBR-0614` from the registry.
pub const COMPILE_MODULE_BUILDER_KIND_UNSUPPORTED_MESSAGE: &str =
    "the swift-only module builder met a non-swift module: {detail}";

/// `HBR-0615` message template.
pub const COMPILE_SCAN_KIND_UNKNOWN: u16 = 615;
/// The message template of `HBR-0615` from the registry.
pub const COMPILE_SCAN_KIND_UNKNOWN_MESSAGE: &str =
    "scan-dependencies module kind is unknown: {detail}";

/// `HBR-0616` message template.
pub const COMPILE_MODULE_DEFINITION_CONFLICT: u16 = 616;
/// The message template of `HBR-0616` from the registry.
pub const COMPILE_MODULE_DEFINITION_CONFLICT_MESSAGE: &str =
    "two targets define module differently: {detail}";

/// `HBR-0617` message template.
pub const COMPILE_PCM_COMMAND_LINE_MISSING: u16 = 617;
/// The message template of `HBR-0617` from the registry.
pub const COMPILE_PCM_COMMAND_LINE_MISSING_MESSAGE: &str =
    "clang module scan entry carries no command line: {detail}";

/// `HBR-0618` message template.
pub const COMPILE_SDK_EXTERNAL_UNRESOLVED: u16 = 618;
/// The message template of `HBR-0618` from the registry.
pub const COMPILE_SDK_EXTERNAL_UNRESOLVED_MESSAGE: &str =
    "sdk external module is unresolved: {detail}";

/// `HBR-0619` message template.
pub const COMPILE_MIXED_TARGET_INVALID: u16 = 619;
/// The message template of `HBR-0619` from the registry.
pub const COMPILE_MIXED_TARGET_INVALID_MESSAGE: &str = "mixed target cannot be planned: {detail}";

/// `HBR-0620` message template.
pub const COMPILE_SETTING_VALUE_INVALID: u16 = 620;
/// The message template of `HBR-0620` from the registry.
pub const COMPILE_SETTING_VALUE_INVALID_MESSAGE: &str =
    "build setting carries an unknown value: {setting}={value}";

/// `HBR-0621` message template.
pub const COMPILE_SETTING_NOT_SUPPORTED: u16 = 621;
/// The message template of `HBR-0621` from the registry.
pub const COMPILE_SETTING_NOT_SUPPORTED_MESSAGE: &str =
    "build setting affects compilation but has no mapping: {setting}";

/// `HBR-0622` message template.
pub const COMPILE_LTO_BACKEND_UNSUPPORTED: u16 = 622;
/// The message template of `HBR-0622` from the registry.
pub const COMPILE_LTO_BACKEND_UNSUPPORTED_MESSAGE: &str =
    "LTO is not supported by the {backend} backend: {detail}";

/// `HBR-0623` message template.
pub const COMPILE_SANITIZER_RUNTIME_UNRESOLVED: u16 = 623;
/// The message template of `HBR-0623` from the registry.
pub const COMPILE_SANITIZER_RUNTIME_UNRESOLVED_MESSAGE: &str =
    "sanitizer runtime library is unresolved: {detail}";

/// `HBR-0624` message template.
pub const COMPILE_SWIFT_INCREMENTAL_PRIMARY_FILES_UNSUPPORTED: u16 = 624;
/// The message template of `HBR-0624` from the registry.
pub const COMPILE_SWIFT_INCREMENTAL_PRIMARY_FILES_UNSUPPORTED_MESSAGE: &str =
    "compile.swift.incremental = primary-files is unsupported: {detail}";

/// `HBR-0625` message template.
pub const COMPILE_SWIFT_INCREMENTAL_STATE_UNREADABLE: u16 = 625;
/// The message template of `HBR-0625` from the registry.
pub const COMPILE_SWIFT_INCREMENTAL_STATE_UNREADABLE_MESSAGE: &str =
    "prior swiftdeps state is unreadable: {detail}";

/// `HBR-0626` message template.
pub const COMPILE_SWIFT_INCREMENTAL_WMO_CONFLICT: u16 = 626;
/// The message template of `HBR-0626` from the registry.
pub const COMPILE_SWIFT_INCREMENTAL_WMO_CONFLICT_MESSAGE: &str =
    "incremental builds do not mix with whole-module builds: {detail}";

/// `HBR-0627` message template.
pub const COMPILE_SWIFT_INCREMENTAL_MODE_UNKNOWN: u16 = 627;
/// The message template of `HBR-0627` from the registry.
pub const COMPILE_SWIFT_INCREMENTAL_MODE_UNKNOWN_MESSAGE: &str =
    "compile.swift.incremental carries an unknown value: {detail}";

/// `HBR-0628` message template.
pub const COMPILE_PROFILE_UNKNOWN: u16 = 628;
/// The message template of `HBR-0628` from the registry.
pub const COMPILE_PROFILE_UNKNOWN_MESSAGE: &str = "build profile is unknown: {value}";

/// `HBR-0629` message template.
pub const COMPILE_COMPILE_CACHE_UNAVAILABLE: u16 = 629;
/// The message template of `HBR-0629` from the registry.
pub const COMPILE_COMPILE_CACHE_UNAVAILABLE_MESSAGE: &str =
    "compiler compile caching is unavailable: {reason}";

/// `HBR-0630` message template.
pub const COMPILE_COMPILE_CACHE_REMARK_INVALID: u16 = 630;
/// The message template of `HBR-0630` from the registry.
pub const COMPILE_COMPILE_CACHE_REMARK_INVALID_MESSAGE: &str =
    "a cache-compile-job remark is malformed: {detail}";

/// `HBR-0631` message template.
pub const COMPILE_COMPILE_CACHE_OUTPUT_IO: u16 = 631;
/// The message template of `HBR-0631` from the registry.
pub const COMPILE_COMPILE_CACHE_OUTPUT_IO_MESSAGE: &str =
    "the compile-cache output store failed: {detail}";

/// `HBR-0632` message template.
pub const COMPILE_BACKDEPLOY_TARGET_INVALID: u16 = 632;
/// The message template of `HBR-0632` from the registry.
pub const COMPILE_BACKDEPLOY_TARGET_INVALID_MESSAGE: &str =
    "the back-deployment consult is invalid: {detail}";

/// `HBR-0633` message template.
pub const COMPILE_DOCC_UNAVAILABLE: u16 = 633;
/// The message template of `HBR-0633` from the registry.
pub const COMPILE_DOCC_UNAVAILABLE_MESSAGE: &str = "the docc toolchain is unavailable: {detail}";

/// `HBR-0634` message template.
pub const COMPILE_DOCC_CATALOG_INVALID: u16 = 634;
/// The message template of `HBR-0634` from the registry.
pub const COMPILE_DOCC_CATALOG_INVALID_MESSAGE: &str = "the .docc catalog is invalid: {detail}";

/// `HBR-0635` message template.
pub const COMPILE_DOCC_CATALOG_AMBIGUOUS: u16 = 635;
/// The message template of `HBR-0635` from the registry.
pub const COMPILE_DOCC_CATALOG_AMBIGUOUS_MESSAGE: &str =
    "the target declares more than one .docc catalog: {detail}";

/// `HBR-0636` message template.
pub const COMPILE_HOSTING_BASE_PATH_INVALID: u16 = 636;
/// The message template of `HBR-0636` from the registry.
pub const COMPILE_HOSTING_BASE_PATH_INVALID_MESSAGE: &str =
    "the static hosting base path is invalid: {detail}";

/// `HBR-0637` message template.
pub const COMPILE_DOCC_OUTPUT_MISSING: u16 = 637;
/// The message template of `HBR-0637` from the registry.
pub const COMPILE_DOCC_OUTPUT_MISSING_MESSAGE: &str =
    "the docc output is missing or unreadable: {detail}";

/// `HBR-0638` message template.
pub const COMPILE_SYMBOL_GRAPH_SOURCES_EMPTY: u16 = 638;
/// The message template of `HBR-0638` from the registry.
pub const COMPILE_SYMBOL_GRAPH_SOURCES_EMPTY_MESSAGE: &str =
    "the target has no sources to extract a symbol graph from: {detail}";

/// `HBR-0701` message template.
pub const LINK_REQUEST_INVALID: u16 = 701;
/// The message template of `HBR-0701` from the registry.
pub const LINK_REQUEST_INVALID_MESSAGE: &str = "link request is invalid: {detail}";

/// `HBR-0702` message template.
pub const LINK_FLAG_UNKNOWN: u16 = 702;
/// The message template of `HBR-0702` from the registry.
pub const LINK_FLAG_UNKNOWN_MESSAGE: &str = "unknown linker flag: {flag}";

/// `HBR-0703` message template.
pub const LINK_PROBE_FAILED: u16 = 703;
/// The message template of `HBR-0703` from the registry.
pub const LINK_PROBE_FAILED_MESSAGE: &str = "linker probe failed: {detail}";

/// `HBR-0704` message template.
pub const LINK_BINARY_UNAVAILABLE: u16 = 704;
/// The message template of `HBR-0704` from the registry.
pub const LINK_BINARY_UNAVAILABLE_MESSAGE: &str = "linker binary is unavailable: {detail}";

/// `HBR-0705` message template.
pub const LINK_TOOL_FAILED: u16 = 705;
/// The message template of `HBR-0705` from the registry.
pub const LINK_TOOL_FAILED_MESSAGE: &str = "link tool invocation failed: {detail}";

/// `HBR-0706` message template.
pub const LINK_OUTPUT_INVALID: u16 = 706;
/// The message template of `HBR-0706` from the registry.
pub const LINK_OUTPUT_INVALID_MESSAGE: &str = "link output is invalid: {detail}";

/// `HBR-0707` message template.
pub const LINK_VERIFICATION_FAILED: u16 = 707;
/// The message template of `HBR-0707` from the registry.
pub const LINK_VERIFICATION_FAILED_MESSAGE: &str =
    "link verification failed: outputs differ: {detail}";

/// `HBR-0708` message template.
pub const LINK_LINK_LIBRARY_UNSUPPORTED: u16 = 708;
/// The message template of `HBR-0708` from the registry.
pub const LINK_LINK_LIBRARY_UNSUPPORTED_MESSAGE: &str =
    "the linker cannot synthesize the library kind: {kind}";

/// `HBR-0709` message template.
pub const LINK_LINK_KEY_INVALID: u16 = 709;
/// The message template of `HBR-0709` from the registry.
pub const LINK_LINK_KEY_INVALID_MESSAGE: &str = "the link key preimage is invalid: {detail}";

/// `HBR-0710` message template.
pub const LINK_PGR_TIME_JSON_INVALID: u16 = 710;
/// The message template of `HBR-0710` from the registry.
pub const LINK_PGR_TIME_JSON_INVALID_MESSAGE: &str = "pgr --time-json output is invalid: {detail}";

/// `HBR-0711` message template.
pub const LINK_DEPENDENCY_INFO_INVALID: u16 = 711;
/// The message template of `HBR-0711` from the registry.
pub const LINK_DEPENDENCY_INFO_INVALID_MESSAGE: &str =
    "the -dependency_info record is invalid: {detail}";

/// `HBR-0712` message template.
pub const LINK_PEREGRINE_PIN_DRIFT: u16 = 712;
/// The message template of `HBR-0712` from the registry.
pub const LINK_PEREGRINE_PIN_DRIFT_MESSAGE: &str =
    "the peregrine.lock pin does not match the probed pgr: {detail}";

/// `HBR-0713` message template.
pub const LINK_PGR_TRACE_INVALID: u16 = 713;
/// The message template of `HBR-0713` from the registry.
pub const LINK_PGR_TRACE_INVALID_MESSAGE: &str = "pgr --trace output is invalid: {detail}";

/// `HBR-0714` message template.
pub const LINK_PEREGRINE_UPSTREAM_GAP: u16 = 714;
/// The message template of `HBR-0714` from the registry.
pub const LINK_PEREGRINE_UPSTREAM_GAP_MESSAGE: &str =
    "a recorded peregrine upstream gap was hit: {detail}";

/// `HBR-0715` message template.
pub const LINK_ARCHIVE_WRITE_FAILED: u16 = 715;
/// The message template of `HBR-0715` from the registry.
pub const LINK_ARCHIVE_WRITE_FAILED_MESSAGE: &str =
    "the static archive could not be written: {detail}";

/// `HBR-0716` message template.
pub const LINK_ARCHIVE_INVALID: u16 = 716;
/// The message template of `HBR-0716` from the registry.
pub const LINK_ARCHIVE_INVALID_MESSAGE: &str = "the static archive is invalid: {detail}";

/// `HBR-0717` message template.
pub const LINK_FAT_CONTAINER_INVALID: u16 = 717;
/// The message template of `HBR-0717` from the registry.
pub const LINK_FAT_CONTAINER_INVALID_MESSAGE: &str = "the fat container is invalid: {detail}";

/// `HBR-0718` message template.
pub const LINK_CPUTYPE_UNSUPPORTED: u16 = 718;
/// The message template of `HBR-0718` from the registry.
pub const LINK_CPUTYPE_UNSUPPORTED_MESSAGE: &str = "the Mach-O cputype is unsupported: {detail}";

/// `HBR-0719` message template.
pub const LINK_DSYM_UUID_MISMATCH: u16 = 719;
/// The message template of `HBR-0719` from the registry.
pub const LINK_DSYM_UUID_MISMATCH_MESSAGE: &str =
    "the dSYM dwarf UUID does not match the binary's: {detail}";

/// `HBR-0720` message template.
pub const LINK_DSYM_PREFIX_LEAK: u16 = 720;
/// The message template of `HBR-0720` from the registry.
pub const LINK_DSYM_PREFIX_LEAK_MESSAGE: &str =
    "the checkout root appears inside the dSYM: {detail}";

/// `HBR-0721` message template.
pub const LINK_DSYM_DEBUG_MAP_MISSING: u16 = 721;
/// The message template of `HBR-0721` from the registry.
pub const LINK_DSYM_DEBUG_MAP_MISSING_MESSAGE: &str =
    "the linker backend emits no debug map: {detail}";

/// `HBR-0722` message template.
pub const LINK_STRIP_REQUEST_INVALID: u16 = 722;
/// The message template of `HBR-0722` from the registry.
pub const LINK_STRIP_REQUEST_INVALID_MESSAGE: &str = "the strip request is invalid: {detail}";

/// `HBR-0723` message template.
pub const LINK_LINK_ORDER_CYCLE: u16 = 723;
/// The message template of `HBR-0723` from the registry.
pub const LINK_LINK_ORDER_CYCLE_MESSAGE: &str =
    "the link input dependencies form a cycle: {detail}";

/// `HBR-0724` message template.
pub const LINK_LINK_ORDER_INVALID: u16 = 724;
/// The message template of `HBR-0724` from the registry.
pub const LINK_LINK_ORDER_INVALID_MESSAGE: &str = "the link order edges are invalid: {detail}";

/// `HBR-0727` message template.
pub const LINK_AUTOLINK_UNSUPPORTED: u16 = 727;
/// The message template of `HBR-0727` from the registry.
pub const LINK_AUTOLINK_UNSUPPORTED_MESSAGE: &str =
    "the backend cannot honor the objects' autolink entries: {detail}";

/// `HBR-0728` message template.
pub const LINK_MERGEABLE_UNSUPPORTED: u16 = 728;
/// The message template of `HBR-0728` from the registry.
pub const LINK_MERGEABLE_UNSUPPORTED_MESSAGE: &str =
    "the backend does not support mergeable libraries: {detail}";

/// `HBR-0729` message template.
pub const LINK_PGRD_PROTO_MISMATCH: u16 = 729;
/// The message template of `HBR-0729` from the registry.
pub const LINK_PGRD_PROTO_MISMATCH_MESSAGE: &str =
    "the pgrd proto mismatched the pinned contract: pinned {pinned}, daemon {daemon}";

/// `HBR-0730` message template.
pub const LINK_PGRD_FRAME_MALFORMED: u16 = 730;
/// The message template of `HBR-0730` from the registry.
pub const LINK_PGRD_FRAME_MALFORMED_MESSAGE: &str = "the pgrd frame is malformed: {detail}";

/// `HBR-0731` message template.
pub const LINK_PGRD_TAG_UNKNOWN: u16 = 731;
/// The message template of `HBR-0731` from the registry.
pub const LINK_PGRD_TAG_UNKNOWN_MESSAGE: &str = "the pgrd frame carries an unknown tag: {tag}";

/// `HBR-0732` message template.
pub const LINK_PGRD_IMAGE_HASH_MISMATCH: u16 = 732;
/// The message template of `HBR-0732` from the registry.
pub const LINK_PGRD_IMAGE_HASH_MISMATCH_MESSAGE: &str =
    "the warm-relink image hash does not verify: {detail}";

/// `HBR-0733` message template.
pub const LINK_PGRD_DAEMON_CRASH: u16 = 733;
/// The message template of `HBR-0733` from the registry.
pub const LINK_PGRD_DAEMON_CRASH_MESSAGE: &str =
    "the resident daemon closed the connection mid-relink: {detail}";

/// `HBR-0734` message template.
pub const LINK_PLATFORM_FLAGS_REFUSED: u16 = 734;
/// The message template of `HBR-0734` from the registry.
pub const LINK_PLATFORM_FLAGS_REFUSED_MESSAGE: &str =
    "the per-platform link policy refused the request: {detail}";

/// `HBR-0735` message template.
pub const LINK_PGRD_DYLIB_UNRESOLVED: u16 = 735;
/// The message template of `HBR-0735` from the registry.
pub const LINK_PGRD_DYLIB_UNRESOLVED_MESSAGE: &str =
    "the pgrd path could not resolve the dylib reference: {detail}";

/// `HBR-0736` message template.
pub const LINK_DEBUG_DYLIB_INVALID: u16 = 736;
/// The message template of `HBR-0736` from the registry.
pub const LINK_DEBUG_DYLIB_INVALID_MESSAGE: &str = "the debug-dylib layout is invalid: {detail}";

/// `HBR-0801` message template.
pub const BUNDLE_PLAN_INVALID: u16 = 801;
/// The message template of `HBR-0801` from the registry.
pub const BUNDLE_PLAN_INVALID_MESSAGE: &str = "bundle plan is invalid: {detail}";

/// `HBR-0802` message template.
pub const BUNDLE_PLIST_KEYS_MISSING: u16 = 802;
/// The message template of `HBR-0802` from the registry.
pub const BUNDLE_PLIST_KEYS_MISSING_MESSAGE: &str = "Info.plist is missing required keys: {keys}";

/// `HBR-0803` message template.
pub const BUNDLE_ASSEMBLY_FAILED: u16 = 803;
/// The message template of `HBR-0803` from the registry.
pub const BUNDLE_ASSEMBLY_FAILED_MESSAGE: &str = "bundle assembly failed at {path}: {detail}";

/// `HBR-0804` message template.
pub const BUNDLE_PRODUCT_NOT_ASSEMBLED: u16 = 804;
/// The message template of `HBR-0804` from the registry.
pub const BUNDLE_PRODUCT_NOT_ASSEMBLED_MESSAGE: &str =
    "product {product} is not assembled as a bundle in phase 1";

/// `HBR-0805` message template.
pub const BUNDLE_TREE_UNREADABLE: u16 = 805;
/// The message template of `HBR-0805` from the registry.
pub const BUNDLE_TREE_UNREADABLE_MESSAGE: &str = "bundle tree is unreadable at {path}: {detail}";

/// `HBR-0806` message template.
pub const BUNDLE_STATE_KEY_INVALID: u16 = 806;
/// The message template of `HBR-0806` from the registry.
pub const BUNDLE_STATE_KEY_INVALID_MESSAGE: &str = "bundle state key is invalid: {detail}";

/// `HBR-0807` message template.
pub const SIGN_SIGNATURE_INPUTS_UNREADABLE: u16 = 807;
/// The message template of `HBR-0807` from the registry.
pub const SIGN_SIGNATURE_INPUTS_UNREADABLE_MESSAGE: &str =
    "bundle signature inputs are unreadable at {path}: {detail}";

/// `HBR-0808` message template.
pub const SIGN_SIGNATURE_MALFORMED: u16 = 808;
/// The message template of `HBR-0808` from the registry.
pub const SIGN_SIGNATURE_MALFORMED_MESSAGE: &str = "existing code signature is malformed: {detail}";

/// `HBR-0809` message template.
pub const SIGN_RESEAL_DOES_NOT_FIT: u16 = 809;
/// The message template of `HBR-0809` from the registry.
pub const SIGN_RESEAL_DOES_NOT_FIT_MESSAGE: &str = "the re-sealed signature does not fit: {detail}";

/// `HBR-0810` message template.
pub const SIGN_BUNDLE_IDENTIFIER_MISSING: u16 = 810;
/// The message template of `HBR-0810` from the registry.
pub const SIGN_BUNDLE_IDENTIFIER_MISSING_MESSAGE: &str = "Info.plist carries no CFBundleIdentifier";

/// `HBR-0811` message template.
pub const BUNDLE_PLIST_FILE_INVALID: u16 = 811;
/// The message template of `HBR-0811` from the registry.
pub const BUNDLE_PLIST_FILE_INVALID_MESSAGE: &str = "the Info.plist input is invalid: {detail}";

/// `HBR-0812` message template.
pub const BUNDLE_BUNDLE_CACHE_UNUSABLE: u16 = 812;
/// The message template of `HBR-0812` from the registry.
pub const BUNDLE_BUNDLE_CACHE_UNUSABLE_MESSAGE: &str = "the cached bundle is unusable: {detail}";

/// `HBR-0813` message template.
pub const BUNDLE_EMBED_INSTALL_NAME_UNRESOLVED: u16 = 813;
/// The message template of `HBR-0813` from the registry.
pub const BUNDLE_EMBED_INSTALL_NAME_UNRESOLVED_MESSAGE: &str =
    "embed install name is unresolved: {detail}";

/// `HBR-0814` message template.
pub const BUNDLE_EMBED_SOURCE_UNREADABLE: u16 = 814;
/// The message template of `HBR-0814` from the registry.
pub const BUNDLE_EMBED_SOURCE_UNREADABLE_MESSAGE: &str =
    "the embed source framework is unreadable: {detail}";

/// `HBR-0815` message template.
pub const BUNDLE_STDLIB_POLICY_INVALID: u16 = 815;
/// The message template of `HBR-0815` from the registry.
pub const BUNDLE_STDLIB_POLICY_INVALID_MESSAGE: &str =
    "the swift-stdlib policy is invalid: {detail}";

/// `HBR-0816` message template.
pub const BUNDLE_RESOURCE_BUNDLE_INVALID: u16 = 816;
/// The message template of `HBR-0816` from the registry.
pub const BUNDLE_RESOURCE_BUNDLE_INVALID_MESSAGE: &str =
    "the SwiftPM resource bundle is invalid: {detail}";

/// `HBR-0817` message template.
pub const BUNDLE_COMPANION_INVALID: u16 = 817;
/// The message template of `HBR-0817` from the registry.
pub const BUNDLE_COMPANION_INVALID_MESSAGE: &str =
    "the watch companion bundle is invalid: {detail}";

/// `HBR-0818` message template.
pub const BUNDLE_DEVICE_FAMILY_INVALID: u16 = 818;
/// The message template of `HBR-0818` from the registry.
pub const BUNDLE_DEVICE_FAMILY_INVALID_MESSAGE: &str =
    "TARGETED_DEVICE_FAMILY is invalid: {detail}";

/// `HBR-0819` message template.
pub const BUNDLE_BACKDEPLOY_DYLIB_INVALID: u16 = 819;
/// The message template of `HBR-0819` from the registry.
pub const BUNDLE_BACKDEPLOY_DYLIB_INVALID_MESSAGE: &str =
    "the back-deployment dylib is invalid: {detail}";

/// `HBR-0820` message template.
pub const BUNDLE_EXTENSION_INVALID: u16 = 820;
/// The message template of `HBR-0820` from the registry.
pub const BUNDLE_EXTENSION_INVALID_MESSAGE: &str =
    "the embedded extension bundle is invalid: {detail}";

/// `HBR-0821` message template.
pub const BUNDLE_EXTENSION_POINT_UNKNOWN: u16 = 821;
/// The message template of `HBR-0821` from the registry.
pub const BUNDLE_EXTENSION_POINT_UNKNOWN_MESSAGE: &str = "the extension point is unknown: {detail}";

/// `HBR-0822` message template.
pub const BUNDLE_IDENTIFIER_PREFIX_INVALID: u16 = 822;
/// The message template of `HBR-0822` from the registry.
pub const BUNDLE_IDENTIFIER_PREFIX_INVALID_MESSAGE: &str =
    "the embedded bundle identifier is not prefixed by the host's: {detail}";

/// `HBR-0823` message template.
pub const BUNDLE_APP_CLIP_INVALID: u16 = 823;
/// The message template of `HBR-0823` from the registry.
pub const BUNDLE_APP_CLIP_INVALID_MESSAGE: &str = "the embedded App Clip is invalid: {detail}";

/// `HBR-0824` message template.
pub const BUNDLE_XPC_SERVICE_INVALID: u16 = 824;
/// The message template of `HBR-0824` from the registry.
pub const BUNDLE_XPC_SERVICE_INVALID_MESSAGE: &str =
    "the embedded XPC service is invalid: {detail}";

/// `HBR-0825` message template.
pub const BUNDLE_XCFRAMEWORK_INVALID: u16 = 825;
/// The message template of `HBR-0825` from the registry.
pub const BUNDLE_XCFRAMEWORK_INVALID_MESSAGE: &str = "the XCFramework plan is invalid: {detail}";

/// `HBR-0826` message template.
pub const BUNDLE_SWIFTINTERFACE_INVALID: u16 = 826;
/// The message template of `HBR-0826` from the registry.
pub const BUNDLE_SWIFTINTERFACE_INVALID_MESSAGE: &str = "the swiftinterface is invalid: {detail}";

/// `HBR-0827` message template.
pub const BUNDLE_SLICE_NOT_FOUND: u16 = 827;
/// The message template of `HBR-0827` from the registry.
pub const BUNDLE_SLICE_NOT_FOUND_MESSAGE: &str =
    "no xcframework slice matches the request: {detail}";

/// `HBR-0828` message template.
pub const BUNDLE_PLATFORM_PLAN_COLLISION: u16 = 828;
/// The message template of `HBR-0828` from the registry.
pub const BUNDLE_PLATFORM_PLAN_COLLISION_MESSAGE: &str =
    "the per-platform bundle plan collides: {detail}";

/// `HBR-0829` message template.
pub const BUNDLE_CATALYST_VERSION_MAP_INCOMPLETE: u16 = 829;
/// The message template of `HBR-0829` from the registry.
pub const BUNDLE_CATALYST_VERSION_MAP_INCOMPLETE_MESSAGE: &str =
    "the Catalyst version map is incomplete: {detail}";

/// `HBR-0901` message template.
pub const CLI_MANIFEST_INVALID: u16 = 901;
/// The message template of `HBR-0901` from the registry.
pub const CLI_MANIFEST_INVALID_MESSAGE: &str = "hobereau.toml is invalid: {detail}";

/// `HBR-0902` message template.
pub const CLI_ORCHESTRATION: u16 = 902;
/// The message template of `HBR-0902` from the registry.
pub const CLI_ORCHESTRATION_MESSAGE: &str = "build orchestration failed: {detail}";

/// `HBR-0903` message template.
pub const CLI_VERIFY_MIRROR: u16 = 903;
/// The message template of `HBR-0903` from the registry.
pub const CLI_VERIFY_MIRROR_MESSAGE: &str = "verify mirror failed: {detail}";

/// `HBR-0904` message template.
pub const CLI_CLEAN: u16 = 904;
/// The message template of `HBR-0904` from the registry.
pub const CLI_CLEAN_MESSAGE: &str = "clean failed: {detail}";

/// `HBR-0905` message template.
pub const CLI_USAGE: u16 = 905;
/// The message template of `HBR-0905` from the registry.
pub const CLI_USAGE_MESSAGE: &str = "usage error: {detail}";

/// `HBR-0906` message template.
pub const CLI_CACHE_FAILED: u16 = 906;
/// The message template of `HBR-0906` from the registry.
pub const CLI_CACHE_FAILED_MESSAGE: &str = "cache operation failed: {detail}";

/// `HBR-0907` message template.
pub const CLI_WHY_UNMATCHED: u16 = 907;
/// The message template of `HBR-0907` from the registry.
pub const CLI_WHY_UNMATCHED_MESSAGE: &str = "no build evidence matches the query: {query}";

/// `HBR-0908` message template.
pub const CLI_DIFF_UNREADABLE: u16 = 908;
/// The message template of `HBR-0908` from the registry.
pub const CLI_DIFF_UNREADABLE_MESSAGE: &str = "diff cannot read the artifacts: {detail}";

/// `HBR-0909` message template.
pub const CLI_EXPLAIN_UNKNOWN_CODE: u16 = 909;
/// The message template of `HBR-0909` from the registry.
pub const CLI_EXPLAIN_UNKNOWN_CODE_MESSAGE: &str = "no diagnostic is registered under {code}";

/// `HBR-0910` message template.
pub const CLI_INIT_REFUSES_OVERWRITE: u16 = 910;
/// The message template of `HBR-0910` from the registry.
pub const CLI_INIT_REFUSES_OVERWRITE_MESSAGE: &str =
    "hobereau.toml exists at {root}; pass --force to overwrite it";

/// `HBR-0911` message template.
pub const CLI_PROFILE_JOURNAL_INVALID: u16 = 911;
/// The message template of `HBR-0911` from the registry.
pub const CLI_PROFILE_JOURNAL_INVALID_MESSAGE: &str =
    "the profile command cannot read the journal at {path}: {detail}";

/// `HBR-0912` message template.
pub const CLI_SHIP_RESOURCE_UNSUPPORTED: u16 = 912;
/// The message template of `HBR-0912` from the registry.
pub const CLI_SHIP_RESOURCE_UNSUPPORTED_MESSAGE: &str = "the resource {path} ({kind}) compiles only through {tool}, which does not run on a Linux host: {options}";

/// `HBR-0913` message template.
pub const CLI_SHIP_MACOS_PROCESS: u16 = 913;
/// The message template of `HBR-0913` from the registry.
pub const CLI_SHIP_MACOS_PROCESS_MESSAGE: &str = "the Linux ship path invoked {tool}, a macOS-only process; the zero-macOS-process contract refuses it";

/// `HBR-0914` message template.
pub const CLI_SHIP_SOURCE_INVALID: u16 = 914;
/// The message template of `HBR-0914` from the registry.
pub const CLI_SHIP_SOURCE_INVALID_MESSAGE: &str =
    "the Linux ship path compiles exactly one Swift source; the app {app} carries {count}";

/// `HBR-0915` message template.
pub const CLI_SHIP_PREFLIGHT_FAILED: u16 = 915;
/// The message template of `HBR-0915` from the registry.
pub const CLI_SHIP_PREFLIGHT_FAILED_MESSAGE: &str = "the preflight over {ipa} reported {count} error-severity findings; the IPA is not validated: {evidence}";

/// `HBR-0917` message template.
pub const CLI_TEST_STREAM_UNREADABLE: u16 = 917;
/// The message template of `HBR-0917` from the registry.
pub const CLI_TEST_STREAM_UNREADABLE_MESSAGE: &str =
    "the recorded swift-testing event stream for {target} does not read: {detail}";

/// `HBR-0918` message template.
pub const CLI_TEST_LANE_UNAVAILABLE: u16 = 918;
/// The message template of `HBR-0918` from the registry.
pub const CLI_TEST_LANE_UNAVAILABLE_MESSAGE: &str =
    "the test target {target} rides the {lane} lane, which runs only on a macOS host";

/// `HBR-0919` message template.
pub const CLI_TEST_RUNNER_UNAVAILABLE: u16 = 919;
/// The message template of `HBR-0919` from the registry.
pub const CLI_TEST_RUNNER_UNAVAILABLE_MESSAGE: &str =
    "the swift toolchain does not answer on this host: {detail}";

/// `HBR-0920` message template.
pub const CLI_PREIMAGE_LEAK: u16 = 920;
/// The message template of `HBR-0920` from the registry.
pub const CLI_PREIMAGE_LEAK_MESSAGE: &str =
    "key preimage for {action} leaks an absolute path at {field}: {path}";

/// `HBR-0921` message template.
pub const CLI_PREIMAGE_UNPARSABLE: u16 = 921;
/// The message template of `HBR-0921` from the registry.
pub const CLI_PREIMAGE_UNPARSABLE_MESSAGE: &str =
    "recorded key preimage for {action} does not reconstruct: {detail}";

/// `HBR-0922` message template.
pub const CLI_BUILD_JOURNAL_UNRECORDED: u16 = 922;
/// The message template of `HBR-0922` from the registry.
pub const CLI_BUILD_JOURNAL_UNRECORDED_MESSAGE: &str = "no journal records build {build}";

/// `HBR-0923` message template.
pub const CLI_HELP_TOPIC_UNKNOWN: u16 = 923;
/// The message template of `HBR-0923` from the registry.
pub const CLI_HELP_TOPIC_UNKNOWN_MESSAGE: &str =
    "help topic {topic} is not one of the registered topics";

/// `HBR-0924` message template.
pub const CLI_CONFIG_KEY_UNKNOWN: u16 = 924;
/// The message template of `HBR-0924` from the registry.
pub const CLI_CONFIG_KEY_UNKNOWN_MESSAGE: &str = "config key {key} is not a writable config key";

/// `HBR-0925` message template.
pub const CLI_CONFIG_VALUE_INVALID: u16 = 925;
/// The message template of `HBR-0925` from the registry.
pub const CLI_CONFIG_VALUE_INVALID_MESSAGE: &str = "config value for {key} is invalid: {detail}";

/// `HBR-0926` message template.
pub const CLI_CONFIG_WRITE_FAILED: u16 = 926;
/// The message template of `HBR-0926` from the registry.
pub const CLI_CONFIG_WRITE_FAILED_MESSAGE: &str = "the user config cannot be written: {detail}";

/// `HBR-0927` message template.
pub const CLI_CONFIG_EDITOR_UNAVAILABLE: u16 = 927;
/// The message template of `HBR-0927` from the registry.
pub const CLI_CONFIG_EDITOR_UNAVAILABLE_MESSAGE: &str =
    "no editor is available for config edit: {detail}";

/// `HBR-0928` message template.
pub const CLI_UPGRADE_CHECK_FAILED: u16 = 928;
/// The message template of `HBR-0928` from the registry.
pub const CLI_UPGRADE_CHECK_FAILED_MESSAGE: &str = "the upgrade check failed: {detail}";

/// `HBR-0929` message template.
pub const CLI_UPGRADE_APPLY_REFUSED: u16 = 929;
/// The message template of `HBR-0929` from the registry.
pub const CLI_UPGRADE_APPLY_REFUSED_MESSAGE: &str = "the upgrade apply refused: {detail}";

/// `HBR-0930` message template.
pub const CLI_DOCTOR_FIX_FAILED: u16 = 930;
/// The message template of `HBR-0930` from the registry.
pub const CLI_DOCTOR_FIX_FAILED_MESSAGE: &str = "the doctor safe fix for {check} failed: {detail}";

/// `HBR-0931` message template.
pub const CLI_PLAN_FINGERPRINT_STORE_INVALID: u16 = 931;
/// The message template of `HBR-0931` from the registry.
pub const CLI_PLAN_FINGERPRINT_STORE_INVALID_MESSAGE: &str =
    "the plan fingerprint store is unusable: {detail}";

/// `HBR-0932` message template.
pub const CLI_SUPPORT_BUNDLE_REFUSED: u16 = 932;
/// The message template of `HBR-0932` from the registry.
pub const CLI_SUPPORT_BUNDLE_REFUSED_MESSAGE: &str = "the support bundle was refused: {detail}";

/// `HBR-0933` message template.
pub const CLI_CRASH_REPORT_INTERNAL: u16 = 933;
/// The message template of `HBR-0933` from the registry.
pub const CLI_CRASH_REPORT_INTERNAL_MESSAGE: &str =
    "internal error: {detail} (the crash report is at {path})";

/// `HBR-0934` message template.
pub const CLI_UNSTABLE_DISABLED: u16 = 934;
/// The message template of `HBR-0934` from the registry.
pub const CLI_UNSTABLE_DISABLED_MESSAGE: &str =
    "the unstable feature {feature} is not enabled, which {surface} needs";

/// `HBR-0935` message template.
pub const CLI_PROJECT_FRONTIER_INVALID: u16 = 935;
/// The message template of `HBR-0935` from the registry.
pub const CLI_PROJECT_FRONTIER_INVALID_MESSAGE: &str =
    "the project root carries no usable project frontier: {detail}";

/// `HBR-1001` message template.
pub const XTASK_FRONT_MATTER_INVALID: u16 = 1001;
/// The message template of `HBR-1001` from the registry.
pub const XTASK_FRONT_MATTER_INVALID_MESSAGE: &str =
    "milestone front matter is invalid: {milestone}: {detail}";

/// `HBR-1002` message template.
pub const XTASK_DEPENDENCY_REFERENCE_INVALID: u16 = 1002;
/// The message template of `HBR-1002` from the registry.
pub const XTASK_DEPENDENCY_REFERENCE_INVALID_MESSAGE: &str =
    "milestone dependency reference is invalid: {milestone} -> {dep}: {detail}";

/// `HBR-1003` message template.
pub const XTASK_INDEX_MISMATCH: u16 = 1003;
/// The message template of `HBR-1003` from the registry.
pub const XTASK_INDEX_MISMATCH_MESSAGE: &str =
    "milestone does not match the ROADMAP index: {milestone}: {detail}";

/// `HBR-1004` message template.
pub const XTASK_GATE_FAILED: u16 = 1004;
/// The message template of `HBR-1004` from the registry.
pub const XTASK_GATE_FAILED_MESSAGE: &str = "gate failed: {gate} exited {exit}";

/// `HBR-1005` message template.
pub const XTASK_FILE_UNREADABLE: u16 = 1005;
/// The message template of `HBR-1005` from the registry.
pub const XTASK_FILE_UNREADABLE_MESSAGE: &str = "repository file unreadable: {path}";

/// `HBR-1006` message template.
pub const EXEC_SPAWN: u16 = 1006;
/// The message template of `HBR-1006` from the registry.
pub const EXEC_SPAWN_MESSAGE: &str = "required tool failed to spawn: {tool}";

/// `HBR-1007` message template.
pub const EXEC_TIMEOUT: u16 = 1007;
/// The message template of `HBR-1007` from the registry.
pub const EXEC_TIMEOUT_MESSAGE: &str = "tool exceeded its timeout: {tool}";

/// `HBR-1008` message template.
pub const EXEC_SPILL: u16 = 1008;
/// The message template of `HBR-1008` from the registry.
pub const EXEC_SPILL_MESSAGE: &str = "output spill write failed: {path}";

/// `HBR-1009` message template.
pub const EXEC_STDIN: u16 = 1009;
/// The message template of `HBR-1009` from the registry.
pub const EXEC_STDIN_MESSAGE: &str = "tool stdin write failed: {tool}";

/// `HBR-1010` message template.
pub const EXEC_GROUP_KILL: u16 = 1010;
/// The message template of `HBR-1010` from the registry.
pub const EXEC_GROUP_KILL_MESSAGE: &str = "process group kill failed for pid {pid}";

/// `HBR-1011` message template.
pub const EXEC_INVALID_REQUEST: u16 = 1011;
/// The message template of `HBR-1011` from the registry.
pub const EXEC_INVALID_REQUEST_MESSAGE: &str = "tool request is invalid: {detail}";

/// `HBR-1012` message template.
pub const EXEC_MANIFEST_INVALID: u16 = 1012;
/// The message template of `HBR-1012` from the registry.
pub const EXEC_MANIFEST_INVALID_MESSAGE: &str = "build manifest is invalid: {detail}";

/// `HBR-1101` message template.
pub const EVENTS_JOURNAL_OPEN: u16 = 1101;
/// The message template of `HBR-1101` from the registry.
pub const EVENTS_JOURNAL_OPEN_MESSAGE: &str = "journal open failed: {path}";

/// `HBR-1102` message template.
pub const EVENTS_JOURNAL_WRITE: u16 = 1102;
/// The message template of `HBR-1102` from the registry.
pub const EVENTS_JOURNAL_WRITE_MESSAGE: &str = "journal write failed: {path}";

/// `HBR-1103` message template.
pub const EVENTS_JOURNAL_INVALID_LINE: u16 = 1103;
/// The message template of `HBR-1103` from the registry.
pub const EVENTS_JOURNAL_INVALID_LINE_MESSAGE: &str = "journal line is not a valid entry: {detail}";

/// `HBR-1104` message template.
pub const EVENTS_EVENT_INVALID: u16 = 1104;
/// The message template of `HBR-1104` from the registry.
pub const EVENTS_EVENT_INVALID_MESSAGE: &str = "event payload does not match its kind: {detail}";

/// `HBR-1105` message template.
pub const EVENTS_BUILD_ID_INVALID: u16 = 1105;
/// The message template of `HBR-1105` from the registry.
pub const EVENTS_BUILD_ID_INVALID_MESSAGE: &str = "build id is not journal-file-safe: {detail}";

/// `HBR-1106` message template.
pub const EVENTS_REDACTOR_INVALID: u16 = 1106;
/// The message template of `HBR-1106` from the registry.
pub const EVENTS_REDACTOR_INVALID_MESSAGE: &str = "redactor registration is invalid: {detail}";

/// `HBR-1107` message template.
pub const EVENTS_TRACE_INVALID: u16 = 1107;
/// The message template of `HBR-1107` from the registry.
pub const EVENTS_TRACE_INVALID_MESSAGE: &str =
    "trace document is not a valid Trace Event Format document: {detail}";

/// `HBR-1108` message template.
pub const EVENTS_EVENTS_PROFILE_INVALID: u16 = 1108;
/// The message template of `HBR-1108` from the registry.
pub const EVENTS_EVENTS_PROFILE_INVALID_MESSAGE: &str =
    "the journal cannot yield a coherent profile: {detail}";

/// `HBR-1109` message template.
pub const EVENTS_EVENTS_ATTRIBUTION_INVALID: u16 = 1109;
/// The message template of `HBR-1109` from the registry.
pub const EVENTS_EVENTS_ATTRIBUTION_INVALID_MESSAGE: &str =
    "compiler timing artifact cannot be ingested: {detail}";

/// `HBR-1110` message template.
pub const EVENTS_PREIMAGE_INVALID: u16 = 1110;
/// The message template of `HBR-1110` from the registry.
pub const EVENTS_PREIMAGE_INVALID_MESSAGE: &str = "key preimage rendering is invalid: {detail}";

/// `HBR-1201` message template.
pub const XCCONFIG_XCCONFIG_SYNTAX: u16 = 1201;
/// The message template of `HBR-1201` from the registry.
pub const XCCONFIG_XCCONFIG_SYNTAX_MESSAGE: &str = "xcconfig syntax error: {detail}";

/// `HBR-1202` message template.
pub const XCCONFIG_XCCONFIG_INCLUDE_MISSING: u16 = 1202;
/// The message template of `HBR-1202` from the registry.
pub const XCCONFIG_XCCONFIG_INCLUDE_MISSING_MESSAGE: &str =
    "could not find included file: {detail}";

/// `HBR-1203` message template.
pub const XCCONFIG_XCCONFIG_INCLUDE_CYCLE: u16 = 1203;
/// The message template of `HBR-1203` from the registry.
pub const XCCONFIG_XCCONFIG_INCLUDE_CYCLE_MESSAGE: &str = "include cycle skipped: {detail}";

/// `HBR-1204` message template.
pub const XCCONFIG_XCCONFIG_UNREADABLE: u16 = 1204;
/// The message template of `HBR-1204` from the registry.
pub const XCCONFIG_XCCONFIG_UNREADABLE_MESSAGE: &str = "xcconfig file is unreadable: {detail}";

/// `HBR-1301` message template.
pub const RESOURCES_RESOURCE_RULE_INVALID: u16 = 1301;
/// The message template of `HBR-1301` from the registry.
pub const RESOURCES_RESOURCE_RULE_INVALID_MESSAGE: &str =
    "resource rule is invalid: {rule}: {detail}";

/// `HBR-1302` message template.
pub const RESOURCES_RESOURCE_INPUT_MISSING: u16 = 1302;
/// The message template of `HBR-1302` from the registry.
pub const RESOURCES_RESOURCE_INPUT_MISSING_MESSAGE: &str =
    "resource input is missing or unreadable: {path}: {detail}";

/// `HBR-1303` message template.
pub const RESOURCES_RESOURCE_PLIST_INVALID: u16 = 1303;
/// The message template of `HBR-1303` from the registry.
pub const RESOURCES_RESOURCE_PLIST_INVALID_MESSAGE: &str = "xml plist is invalid: {path}: {detail}";

/// `HBR-1304` message template.
pub const RESOURCES_RESOURCE_PLIST_COMPILE_FAILED: u16 = 1304;
/// The message template of `HBR-1304` from the registry.
pub const RESOURCES_RESOURCE_PLIST_COMPILE_FAILED_MESSAGE: &str =
    "binary plist compile refused: {detail}";

/// `HBR-1305` message template.
pub const RESOURCES_RESOURCE_STRINGS_INVALID: u16 = 1305;
/// The message template of `HBR-1305` from the registry.
pub const RESOURCES_RESOURCE_STRINGS_INVALID_MESSAGE: &str =
    ".strings syntax error: {path}:{line}: {detail}";

/// `HBR-1306` message template.
pub const RESOURCES_RESOURCE_STRINGSDICT_INVALID: u16 = 1306;
/// The message template of `HBR-1306` from the registry.
pub const RESOURCES_RESOURCE_STRINGSDICT_INVALID_MESSAGE: &str =
    ".stringsdict is invalid: {path}: {detail}";

/// `HBR-1307` message template.
pub const RESOURCES_RESOURCE_CATALOG_INVALID: u16 = 1307;
/// The message template of `HBR-1307` from the registry.
pub const RESOURCES_RESOURCE_CATALOG_INVALID_MESSAGE: &str =
    ".xcstrings is invalid: {path}: {detail}";

/// `HBR-1308` message template.
pub const RESOURCES_RESOURCE_CATALOG_LOCALIZATION_INVALID: u16 = 1308;
/// The message template of `HBR-1308` from the registry.
pub const RESOURCES_RESOURCE_CATALOG_LOCALIZATION_INVALID_MESSAGE: &str =
    ".xcstrings localization is invalid: {path}: {locale}/{key}: {detail}";

/// `HBR-1309` message template.
pub const RESOURCES_RESOURCE_DEVELOPMENT_REGION_STRINGS_MISSING: u16 = 1309;
/// The message template of `HBR-1309` from the registry.
pub const RESOURCES_RESOURCE_DEVELOPMENT_REGION_STRINGS_MISSING_MESSAGE: &str =
    "development region {development_region} is missing strings keys: {missing_keys}";

/// `HBR-1310` message template.
pub const RESOURCES_RESOURCE_PRIVACY_INVALID: u16 = 1310;
/// The message template of `HBR-1310` from the registry.
pub const RESOURCES_RESOURCE_PRIVACY_INVALID_MESSAGE: &str =
    ".xcprivacy is invalid: {path}: {detail}";

/// `HBR-1311` message template.
pub const RESOURCES_RESOURCE_PRIVACY_REASON_UNKNOWN: u16 = 1311;
/// The message template of `HBR-1311` from the registry.
pub const RESOURCES_RESOURCE_PRIVACY_REASON_UNKNOWN_MESSAGE: &str =
    ".xcprivacy declares unknown required-reason code {reason} for {category}";

/// `HBR-1312` message template.
pub const RESOURCES_RESOURCE_OUTPUT_WRITE_FAILED: u16 = 1312;
/// The message template of `HBR-1312` from the registry.
pub const RESOURCES_RESOURCE_OUTPUT_WRITE_FAILED_MESSAGE: &str =
    "resource output write failed: {path}: {detail}";

/// `HBR-1313` message template.
pub const RESOURCES_RESOURCE_CACHE_UNUSABLE: u16 = 1313;
/// The message template of `HBR-1313` from the registry.
pub const RESOURCES_RESOURCE_CACHE_UNUSABLE_MESSAGE: &str =
    "cached resource consult is unusable: {detail}";

/// `HBR-1314` message template.
pub const RESOURCES_RESOURCE_KEY_INVALID: u16 = 1314;
/// The message template of `HBR-1314` from the registry.
pub const RESOURCES_RESOURCE_KEY_INVALID_MESSAGE: &str = "resource action key is invalid: {detail}";

/// `HBR-1315` message template.
pub const RESOURCES_RESOURCE_ENGINE_UNSUPPORTED: u16 = 1315;
/// The message template of `HBR-1315` from the registry.
pub const RESOURCES_RESOURCE_ENGINE_UNSUPPORTED_MESSAGE: &str =
    "resource engine is not available natively: {engine}: {detail}";

/// `HBR-1316` message template.
pub const RESOURCES_RESOURCE_DEVICE_VARIATION_UNKNOWN: u16 = 1316;
/// The message template of `HBR-1316` from the registry.
pub const RESOURCES_RESOURCE_DEVICE_VARIATION_UNKNOWN_MESSAGE: &str =
    ".xcstrings device variation is unknown: {path}: {device}";

/// `HBR-1317` message template.
pub const RESOURCES_RESOURCE_ASSET_CONTENTS_INVALID: u16 = 1317;
/// The message template of `HBR-1317` from the registry.
pub const RESOURCES_RESOURCE_ASSET_CONTENTS_INVALID_MESSAGE: &str =
    "asset catalog is invalid: {path}: {detail}";

/// `HBR-1318` message template.
pub const RESOURCES_RESOURCE_ASSET_TOOL_UNAVAILABLE: u16 = 1318;
/// The message template of `HBR-1318` from the registry.
pub const RESOURCES_RESOURCE_ASSET_TOOL_UNAVAILABLE_MESSAGE: &str =
    "asset tool is unavailable on this host: {tool}: {detail}";

/// `HBR-1319` message template.
pub const RESOURCES_RESOURCE_ASSET_TOOL_DIAGNOSTICS: u16 = 1319;
/// The message template of `HBR-1319` from the registry.
pub const RESOURCES_RESOURCE_ASSET_TOOL_DIAGNOSTICS_MESSAGE: &str =
    "asset tool reported catalog errors: {detail}";

/// `HBR-1320` message template.
pub const RESOURCES_RESOURCE_ASSET_TOOL_RUN_FAILED: u16 = 1320;
/// The message template of `HBR-1320` from the registry.
pub const RESOURCES_RESOURCE_ASSET_TOOL_RUN_FAILED_MESSAGE: &str =
    "asset tool run failed: {detail}";

/// `HBR-1321` message template.
pub const RESOURCES_RESOURCE_ASSET_PLIST_MERGE_INVALID: u16 = 1321;
/// The message template of `HBR-1321` from the registry.
pub const RESOURCES_RESOURCE_ASSET_PLIST_MERGE_INVALID_MESSAGE: &str =
    "asset info plist merge refused: {detail}";

/// `HBR-1322` message template.
pub const RESOURCES_RESOURCE_IB_PLAN_INVALID: u16 = 1322;
/// The message template of `HBR-1322` from the registry.
pub const RESOURCES_RESOURCE_IB_PLAN_INVALID_MESSAGE: &str =
    "interface builder plan is invalid: {input}: {detail}";

/// `HBR-1323` message template.
pub const RESOURCES_RESOURCE_IB_TOOL_UNAVAILABLE: u16 = 1323;
/// The message template of `HBR-1323` from the registry.
pub const RESOURCES_RESOURCE_IB_TOOL_UNAVAILABLE_MESSAGE: &str =
    "interface builder tool is unavailable on this host: {tool}: {detail}";

/// `HBR-1324` message template.
pub const RESOURCES_RESOURCE_IB_TOOL_DIAGNOSTICS: u16 = 1324;
/// The message template of `HBR-1324` from the registry.
pub const RESOURCES_RESOURCE_IB_TOOL_DIAGNOSTICS_MESSAGE: &str =
    "interface builder tool reported document errors: {detail}";

/// `HBR-1325` message template.
pub const RESOURCES_RESOURCE_IB_TOOL_RUN_FAILED: u16 = 1325;
/// The message template of `HBR-1325` from the registry.
pub const RESOURCES_RESOURCE_IB_TOOL_RUN_FAILED_MESSAGE: &str =
    "interface builder tool run failed: {detail}";

/// `HBR-1326` message template.
pub const RESOURCES_RESOURCE_METAL_PLAN_INVALID: u16 = 1326;
/// The message template of `HBR-1326` from the registry.
pub const RESOURCES_RESOURCE_METAL_PLAN_INVALID_MESSAGE: &str =
    "metal plan is invalid: {input}: {detail}";

/// `HBR-1327` message template.
pub const RESOURCES_RESOURCE_METAL_TOOL_UNAVAILABLE: u16 = 1327;
/// The message template of `HBR-1327` from the registry.
pub const RESOURCES_RESOURCE_METAL_TOOL_UNAVAILABLE_MESSAGE: &str =
    "metal tool is unavailable on this host: {tool}: {detail}";

/// `HBR-1328` message template.
pub const RESOURCES_RESOURCE_METAL_DEPFILE_INVALID: u16 = 1328;
/// The message template of `HBR-1328` from the registry.
pub const RESOURCES_RESOURCE_METAL_DEPFILE_INVALID_MESSAGE: &str =
    "metal depfile is invalid: {path}: {detail}";

/// `HBR-1329` message template.
pub const RESOURCES_RESOURCE_METAL_TOOL_RUN_FAILED: u16 = 1329;
/// The message template of `HBR-1329` from the registry.
pub const RESOURCES_RESOURCE_METAL_TOOL_RUN_FAILED_MESSAGE: &str =
    "metal tool run failed: {detail}";

/// `HBR-1330` message template.
pub const RESOURCES_RESOURCE_MODELS_PLAN_INVALID: u16 = 1330;
/// The message template of `HBR-1330` from the registry.
pub const RESOURCES_RESOURCE_MODELS_PLAN_INVALID_MESSAGE: &str =
    "models plan is invalid: {input}: {detail}";

/// `HBR-1331` message template.
pub const RESOURCES_RESOURCE_MODELS_TOOL_UNAVAILABLE: u16 = 1331;
/// The message template of `HBR-1331` from the registry.
pub const RESOURCES_RESOURCE_MODELS_TOOL_UNAVAILABLE_MESSAGE: &str =
    "models tool is unavailable on this host: {tool}: {detail}";

/// `HBR-1332` message template.
pub const RESOURCES_RESOURCE_MODELS_TOOL_RUN_FAILED: u16 = 1332;
/// The message template of `HBR-1332` from the registry.
pub const RESOURCES_RESOURCE_MODELS_TOOL_RUN_FAILED_MESSAGE: &str =
    "models tool run failed: {detail}";

/// `HBR-1404` message template.
pub const SIGN_SIGNING_IDENTITY_UNREADABLE: u16 = 1404;
/// The message template of `HBR-1404` from the registry.
pub const SIGN_SIGNING_IDENTITY_UNREADABLE_MESSAGE: &str =
    "signing identity is unreadable: {detail}";

/// `HBR-1405` message template.
pub const SIGN_SIGNING_IDENTITY_KEY_UNSUPPORTED: u16 = 1405;
/// The message template of `HBR-1405` from the registry.
pub const SIGN_SIGNING_IDENTITY_KEY_UNSUPPORTED_MESSAGE: &str =
    "signing identity key algorithm is unsupported: {detail}";

/// `HBR-1406` message template.
pub const SIGN_CMS_MALFORMED: u16 = 1406;
/// The message template of `HBR-1406` from the registry.
pub const SIGN_CMS_MALFORMED_MESSAGE: &str = "the CMS signature blob is malformed: {detail}";

/// `HBR-1407` message template.
pub const SIGN_CMS_SIGNATURE_INVALID: u16 = 1407;
/// The message template of `HBR-1407` from the registry.
pub const SIGN_CMS_SIGNATURE_INVALID_MESSAGE: &str = "the CMS signature does not verify: {detail}";

/// `HBR-1408` message template.
pub const SIGN_CMS_CHAIN_UNVERIFIED: u16 = 1408;
/// The message template of `HBR-1408` from the registry.
pub const SIGN_CMS_CHAIN_UNVERIFIED_MESSAGE: &str =
    "the CMS certificate chain does not verify: {detail}";

/// `HBR-1409` message template.
pub const SIGN_CERTIFICATE_EXPIRED: u16 = 1409;
/// The message template of `HBR-1409` from the registry.
pub const SIGN_CERTIFICATE_EXPIRED_MESSAGE: &str = "certificate expired or not yet valid: {detail}";

/// `HBR-1410` message template.
pub const SIGN_TIMESTAMP_UNREACHABLE: u16 = 1410;
/// The message template of `HBR-1410` from the registry.
pub const SIGN_TIMESTAMP_UNREACHABLE_MESSAGE: &str =
    "the timestamp authority is unreachable: {detail}";

/// `HBR-1411` message template.
pub const SIGN_TIMESTAMP_REFUSED: u16 = 1411;
/// The message template of `HBR-1411` from the registry.
pub const SIGN_TIMESTAMP_REFUSED_MESSAGE: &str =
    "the timestamp authority refused the request: {detail}";

/// `HBR-1412` message template.
pub const SIGN_DESIGNATED_REQUIREMENT_INVALID: u16 = 1412;
/// The message template of `HBR-1412` from the registry.
pub const SIGN_DESIGNATED_REQUIREMENT_INVALID_MESSAGE: &str =
    "the designated requirement is invalid: {detail}";

/// `HBR-1413` message template.
pub const SIGN_ENTITLEMENTS_INVALID: u16 = 1413;
/// The message template of `HBR-1413` from the registry.
pub const SIGN_ENTITLEMENTS_INVALID_MESSAGE: &str = "the entitlements payload is invalid: {detail}";

/// `HBR-1414` message template.
pub const SIGN_PROFILE_UNREADABLE: u16 = 1414;
/// The message template of `HBR-1414` from the registry.
pub const SIGN_PROFILE_UNREADABLE_MESSAGE: &str = "provisioning profile is unreadable: {detail}";

/// `HBR-1415` message template.
pub const SIGN_PROFILE_CMS_INVALID: u16 = 1415;
/// The message template of `HBR-1415` from the registry.
pub const SIGN_PROFILE_CMS_INVALID_MESSAGE: &str =
    "provisioning profile signature is invalid: {detail}";

/// `HBR-1416` message template.
pub const SIGN_PROFILE_PAYLOAD_INVALID: u16 = 1416;
/// The message template of `HBR-1416` from the registry.
pub const SIGN_PROFILE_PAYLOAD_INVALID_MESSAGE: &str =
    "provisioning profile payload is invalid: {detail}";

/// `HBR-1501` message template.
pub const DIST_ASC_KEY_UNREADABLE: u16 = 1501;
/// The message template of `HBR-1501` from the registry.
pub const DIST_ASC_KEY_UNREADABLE_MESSAGE: &str =
    "the App Store Connect API key is unreadable: {detail}";

/// `HBR-1502` message template.
pub const DIST_ASC_JWT_SIGN_FAILED: u16 = 1502;
/// The message template of `HBR-1502` from the registry.
pub const DIST_ASC_JWT_SIGN_FAILED_MESSAGE: &str = "the ES256 token signature failed: {detail}";

/// `HBR-1503` message template.
pub const DIST_ASC_WRITES_BLOCKED: u16 = 1503;
/// The message template of `HBR-1503` from the registry.
pub const DIST_ASC_WRITES_BLOCKED_MESSAGE: &str =
    "a write operation was refused because writes are not allowed: {op}";

/// `HBR-1504` message template.
pub const DIST_ASC_REQUEST_INVALID: u16 = 1504;
/// The message template of `HBR-1504` from the registry.
pub const DIST_ASC_REQUEST_INVALID_MESSAGE: &str =
    "the App Store Connect request is invalid: {detail}";

/// `HBR-1505` message template.
pub const DIST_ASC_RESPONSE_INVALID: u16 = 1505;
/// The message template of `HBR-1505` from the registry.
pub const DIST_ASC_RESPONSE_INVALID_MESSAGE: &str =
    "the App Store Connect response does not parse: {detail}";

/// `HBR-1506` message template.
pub const DIST_EXPORT_PROFILE_UNMATCHED: u16 = 1506;
/// The message template of `HBR-1506` from the registry.
pub const DIST_EXPORT_PROFILE_UNMATCHED_MESSAGE: &str =
    "the export found no matching provisioning profile: {detail}";

/// `HBR-1507` message template.
pub const DIST_PREFLIGHT_INPUT_INVALID: u16 = 1507;
/// The message template of `HBR-1507` from the registry.
pub const DIST_PREFLIGHT_INPUT_INVALID_MESSAGE: &str =
    "the preflight input is not a supported bundle: {detail}";

/// `HBR-1508` message template.
pub const DIST_IPA_CONTAINER_UNREADABLE: u16 = 1508;
/// The message template of `HBR-1508` from the registry.
pub const DIST_IPA_CONTAINER_UNREADABLE_MESSAGE: &str = "the IPA container does not read: {detail}";

/// `HBR-1509` message template.
pub const DIST_NOTARY_RESPONSE_INVALID: u16 = 1509;
/// The message template of `HBR-1509` from the registry.
pub const DIST_NOTARY_RESPONSE_INVALID_MESSAGE: &str =
    "the Notary API response does not parse: {detail}";

/// `HBR-1510` message template.
pub const DIST_NOTARY_LOG_ISSUE: u16 = 1510;
/// The message template of `HBR-1510` from the registry.
pub const DIST_NOTARY_LOG_ISSUE_MESSAGE: &str = "the notarization log reports an issue: {detail}";

/// `HBR-1511` message template.
pub const DIST_NOTARY_LOG_UNREADABLE: u16 = 1511;
/// The message template of `HBR-1511` from the registry.
pub const DIST_NOTARY_LOG_UNREADABLE_MESSAGE: &str = "the notarization log does not read: {detail}";

/// `HBR-1512` message template.
pub const DIST_STAPLER_UNAVAILABLE: u16 = 1512;
/// The message template of `HBR-1512` from the registry.
pub const DIST_STAPLER_UNAVAILABLE_MESSAGE: &str =
    "the stapler delegation cannot run on this host: {detail}";

/// `HBR-1513` message template.
pub const DIST_STAPLER_FAILED: u16 = 1513;
/// The message template of `HBR-1513` from the registry.
pub const DIST_STAPLER_FAILED_MESSAGE: &str = "the stapler tool failed (exit {exit}): {detail}";

/// `HBR-1514` message template.
pub const DIST_ZIP_SOURCE_INVALID: u16 = 1514;
/// The message template of `HBR-1514` from the registry.
pub const DIST_ZIP_SOURCE_INVALID_MESSAGE: &str =
    "the zip source tree is unreadable or the target unwritable: {detail}";

/// `HBR-1515` message template.
pub const DIST_ZIP_CONTAINER_UNREADABLE: u16 = 1515;
/// The message template of `HBR-1515` from the registry.
pub const DIST_ZIP_CONTAINER_UNREADABLE_MESSAGE: &str = "the zip container does not read: {detail}";

/// `HBR-1516` message template.
pub const DIST_PKG_SOURCE_INVALID: u16 = 1516;
/// The message template of `HBR-1516` from the registry.
pub const DIST_PKG_SOURCE_INVALID_MESSAGE: &str =
    "the pkg payload tree is unreadable or the spec invalid: {detail}";

/// `HBR-1517` message template.
pub const DIST_PKG_CONTAINER_UNREADABLE: u16 = 1517;
/// The message template of `HBR-1517` from the registry.
pub const DIST_PKG_CONTAINER_UNREADABLE_MESSAGE: &str = "the pkg container does not read: {detail}";

/// `HBR-1518` message template.
pub const DIST_PKG_SIGNATURE_FAILED: u16 = 1518;
/// The message template of `HBR-1518` from the registry.
pub const DIST_PKG_SIGNATURE_FAILED_MESSAGE: &str = "the pkg signature step failed: {detail}";

/// `HBR-1519` message template.
pub const DIST_DMG_SOURCE_INVALID: u16 = 1519;
/// The message template of `HBR-1519` from the registry.
pub const DIST_DMG_SOURCE_INVALID_MESSAGE: &str =
    "the dmg source tree or digest record is unreadable: {detail}";

/// `HBR-1520` message template.
pub const DIST_DMG_DIGEST_MISMATCH: u16 = 1520;
/// The message template of `HBR-1520` from the registry.
pub const DIST_DMG_DIGEST_MISMATCH_MESSAGE: &str =
    "the tree digest does not match the record: recorded {recorded}, computed {computed}";

/// `HBR-1521` message template.
pub const DIST_DMG_UNAVAILABLE: u16 = 1521;
/// The message template of `HBR-1521` from the registry.
pub const DIST_DMG_UNAVAILABLE_MESSAGE: &str =
    "the dmg delegation cannot run on this host: {detail}";

/// `HBR-1522` message template.
pub const DIST_DMG_FAILED: u16 = 1522;
/// The message template of `HBR-1522` from the registry.
pub const DIST_DMG_FAILED_MESSAGE: &str = "the hdiutil tool failed (exit {exit}): {detail}";

/// `HBR-1523` message template.
pub const DIST_ASC_UPLOAD_SOURCE_INVALID: u16 = 1523;
/// The message template of `HBR-1523` from the registry.
pub const DIST_ASC_UPLOAD_SOURCE_INVALID_MESSAGE: &str =
    "the upload source file or spec is invalid: {detail}";

/// `HBR-1524` message template.
pub const DIST_ASC_PROCESSING_ERROR: u16 = 1524;
/// The message template of `HBR-1524` from the registry.
pub const DIST_ASC_PROCESSING_ERROR_MESSAGE: &str =
    "App Store Connect reported a build-processing error (ASC code {code}): {description}";

/// `HBR-1525` message template.
pub const DIST_ASC_UPLOAD_RESPONSE_INVALID: u16 = 1525;
/// The message template of `HBR-1525` from the registry.
pub const DIST_ASC_UPLOAD_RESPONSE_INVALID_MESSAGE: &str =
    "the App Store Connect upload response does not parse: {detail}";

/// `HBR-1526` message template.
pub const DIST_ASC_CHUNK_UPLOAD_FAILED: u16 = 1526;
/// The message template of `HBR-1526` from the registry.
pub const DIST_ASC_CHUNK_UPLOAD_FAILED_MESSAGE: &str =
    "the chunk upload failed (chunk {index}, status {status})";

/// `HBR-1527` message template.
pub const DIST_ASC_TRANSPORTER_UNAVAILABLE: u16 = 1527;
/// The message template of `HBR-1527` from the registry.
pub const DIST_ASC_TRANSPORTER_UNAVAILABLE_MESSAGE: &str =
    "the iTMSTransporter delegation cannot run on this host: {detail}";

/// `HBR-1528` message template.
pub const DIST_ASC_TRANSPORTER_FAILED: u16 = 1528;
/// The message template of `HBR-1528` from the registry.
pub const DIST_ASC_TRANSPORTER_FAILED_MESSAGE: &str =
    "the iTMSTransporter tool failed (exit {exit}): {detail}";

/// `HBR-1529` message template.
pub const DIST_IDENTITY_SOURCE_UNREADABLE: u16 = 1529;
/// The message template of `HBR-1529` from the registry.
pub const DIST_IDENTITY_SOURCE_UNREADABLE_MESSAGE: &str =
    "the pre-signature digest's input does not read: {detail}";

/// `HBR-1530` message template.
pub const DIST_SHIP_IDENTITY_MISMATCH: u16 = 1530;
/// The message template of `HBR-1530` from the registry.
pub const DIST_SHIP_IDENTITY_MISMATCH_MESSAGE: &str =
    "the Linux pre-signature digest {linux} differs from the macOS reference {macos}";

/// `HBR-1531` message template.
pub const DIST_ZIP_ENTRY_UNSAFE: u16 = 1531;
/// The message template of `HBR-1531` from the registry.
pub const DIST_ZIP_ENTRY_UNSAFE_MESSAGE: &str = "the zip carries an unsafe entry: {detail}";

/// `HBR-1532` message template.
pub const DIST_TICKET_UNREADABLE: u16 = 1532;
/// The message template of `HBR-1532` from the registry.
pub const DIST_TICKET_UNREADABLE_MESSAGE: &str = "the stapled ticket does not read: {detail}";

/// `HBR-1601` message template.
pub const DEVICE_DEVICE_LIST_UNREADABLE: u16 = 1601;
/// The message template of `HBR-1601` from the registry.
pub const DEVICE_DEVICE_LIST_UNREADABLE_MESSAGE: &str =
    "the simctl device list does not read: {detail}";

/// `HBR-1602` message template.
pub const DEVICE_DEVICE_UNMATCHED: u16 = 1602;
/// The message template of `HBR-1602` from the registry.
pub const DEVICE_DEVICE_UNMATCHED_MESSAGE: &str =
    "the destination spec matches no simulator device: {detail}";

/// `HBR-1603` message template.
pub const DEVICE_DEVICE_BOOT_FAILED: u16 = 1603;
/// The message template of `HBR-1603` from the registry.
pub const DEVICE_DEVICE_BOOT_FAILED_MESSAGE: &str = "the simulator boot failed: {detail}";

/// `HBR-1604` message template.
pub const DEVICE_DEVICE_INSTALL_FAILED: u16 = 1604;
/// The message template of `HBR-1604` from the registry.
pub const DEVICE_DEVICE_INSTALL_FAILED_MESSAGE: &str = "the app install failed: {detail}";

/// `HBR-1605` message template.
pub const DEVICE_DEVICE_LAUNCH_FAILED: u16 = 1605;
/// The message template of `HBR-1605` from the registry.
pub const DEVICE_DEVICE_LAUNCH_FAILED_MESSAGE: &str = "the app launch failed: {detail}";

/// `HBR-1606` message template.
pub const DEVICE_DEVICE_STREAM_UNREADABLE: u16 = 1606;
/// The message template of `HBR-1606` from the registry.
pub const DEVICE_DEVICE_STREAM_UNREADABLE_MESSAGE: &str = "the log stream does not read: {detail}";

/// `HBR-1607` message template.
pub const DEVICE_DEVICE_TERMINATE_FAILED: u16 = 1607;
/// The message template of `HBR-1607` from the registry.
pub const DEVICE_DEVICE_TERMINATE_FAILED_MESSAGE: &str = "the app terminate failed: {detail}";

/// `HBR-1608` message template.
pub const DEVICE_DEVICE_CLONE_FAILED: u16 = 1608;
/// The message template of `HBR-1608` from the registry.
pub const DEVICE_DEVICE_CLONE_FAILED_MESSAGE: &str = "the device clone or delete failed: {detail}";

/// `HBR-1609` message template.
pub const DEVICE_DEVICE_SPEC_INVALID: u16 = 1609;
/// The message template of `HBR-1609` from the registry.
pub const DEVICE_DEVICE_SPEC_INVALID_MESSAGE: &str = "the run spec is invalid: {detail}";

/// `HBR-1610` message template.
pub const DEVICE_SIMCTL_UNAVAILABLE: u16 = 1610;
/// The message template of `HBR-1610` from the registry.
pub const DEVICE_SIMCTL_UNAVAILABLE_MESSAGE: &str =
    "the simctl delegation cannot run on this host: {detail}";

/// `HBR-1611` message template.
pub const DEVICE_DEVICECTL_OUTPUT_UNREADABLE: u16 = 1611;
/// The message template of `HBR-1611` from the registry.
pub const DEVICE_DEVICECTL_OUTPUT_UNREADABLE_MESSAGE: &str =
    "the devicectl output does not read: {detail}";

/// `HBR-1612` message template.
pub const DEVICE_DEVICECTL_FAILED: u16 = 1612;
/// The message template of `HBR-1612` from the registry.
pub const DEVICE_DEVICECTL_FAILED_MESSAGE: &str = "the devicectl verb failed: {detail}";

/// `HBR-1613` message template.
pub const DEVICE_DEVICECTL_UNAVAILABLE: u16 = 1613;
/// The message template of `HBR-1613` from the registry.
pub const DEVICE_DEVICECTL_UNAVAILABLE_MESSAGE: &str =
    "the devicectl delegation cannot run on this host: {detail}";

/// `HBR-1614` message template.
pub const DEVICE_DEVICE_SELECTION_AMBIGUOUS: u16 = 1614;
/// The message template of `HBR-1614` from the registry.
pub const DEVICE_DEVICE_SELECTION_AMBIGUOUS_MESSAGE: &str =
    "the device selection is ambiguous: {detail}";

/// `HBR-1615` message template.
pub const DEVICE_DEVICE_SELECTION_UNMATCHED: u16 = 1615;
/// The message template of `HBR-1615` from the registry.
pub const DEVICE_DEVICE_SELECTION_UNMATCHED_MESSAGE: &str =
    "the device selection matches no device: {detail}";

/// `HBR-1616` message template.
pub const DEVICE_PROFILE_DEVICE_MISMATCH: u16 = 1616;
/// The message template of `HBR-1616` from the registry.
pub const DEVICE_PROFILE_DEVICE_MISMATCH_MESSAGE: &str =
    "the profile does not provision the device: profile {profile} does not list device {device}";

/// `HBR-1617` message template.
pub const DEVICE_PROFILE_UNREADABLE: u16 = 1617;
/// The message template of `HBR-1617` from the registry.
pub const DEVICE_PROFILE_UNREADABLE_MESSAGE: &str =
    "the provisioning profile does not read: {detail}";

/// `HBR-1618` message template.
pub const DEVICE_USBMUXD_LINK_FAILED: u16 = 1618;
/// The message template of `HBR-1618` from the registry.
pub const DEVICE_USBMUXD_LINK_FAILED_MESSAGE: &str = "the usbmuxd link failed: {detail}";

/// `HBR-1619` message template.
pub const DEVICE_INSTALL_PROXY_FAILED: u16 = 1619;
/// The message template of `HBR-1619` from the registry.
pub const DEVICE_INSTALL_PROXY_FAILED_MESSAGE: &str = "the device install failed: {detail}";

/// `HBR-1620` message template.
pub const DEVICE_STRIPPED_WITHOUT_DSYM: u16 = 1620;
/// The message template of `HBR-1620` from the registry.
pub const DEVICE_STRIPPED_WITHOUT_DSYM_MESSAGE: &str =
    "the binary is stripped without a dSYM: {detail}";

/// `HBR-1621` message template.
pub const DEVICE_LLDB_DAP_UNAVAILABLE: u16 = 1621;
/// The message template of `HBR-1621` from the registry.
pub const DEVICE_LLDB_DAP_UNAVAILABLE_MESSAGE: &str =
    "the lldb-dap delegation cannot run on this host: {detail}";

/// `HBR-1622` message template.
pub const DEVICE_DAP_FRAME_UNREADABLE: u16 = 1622;
/// The message template of `HBR-1622` from the registry.
pub const DEVICE_DAP_FRAME_UNREADABLE_MESSAGE: &str = "the DAP session does not read: {detail}";

/// `HBR-1623` message template.
pub const DEVICE_DAP_HANDSHAKE_INVALID: u16 = 1623;
/// The message template of `HBR-1623` from the registry.
pub const DEVICE_DAP_HANDSHAKE_INVALID_MESSAGE: &str = "the DAP handshake is invalid: {detail}";

/// `HBR-1624` message template.
pub const DEVICE_VSCODE_DOCUMENT_INVALID: u16 = 1624;
/// The message template of `HBR-1624` from the registry.
pub const DEVICE_VSCODE_DOCUMENT_INVALID_MESSAGE: &str =
    "the VS Code document does not validate: {detail}";

/// `HBR-1625` message template.
pub const DEVICE_XCTRACE_UNAVAILABLE: u16 = 1625;
/// The message template of `HBR-1625` from the registry.
pub const DEVICE_XCTRACE_UNAVAILABLE_MESSAGE: &str =
    "the xctrace delegation cannot run on this host: {detail}";

/// `HBR-1626` message template.
pub const DEVICE_XCTRACE_VERB_FAILED: u16 = 1626;
/// The message template of `HBR-1626` from the registry.
pub const DEVICE_XCTRACE_VERB_FAILED_MESSAGE: &str = "the xctrace verb failed: {detail}";

/// `HBR-1627` message template.
pub const DEVICE_XCTRACE_TEMPLATE_MISSING: u16 = 1627;
/// The message template of `HBR-1627` from the registry.
pub const DEVICE_XCTRACE_TEMPLATE_MISSING_MESSAGE: &str = "the template is unknown: {detail}";

/// `HBR-1628` message template.
pub const DEVICE_TRACE_EXPORT_UNREADABLE: u16 = 1628;
/// The message template of `HBR-1628` from the registry.
pub const DEVICE_TRACE_EXPORT_UNREADABLE_MESSAGE: &str =
    "the trace export does not read as the documented shape: {detail}";

/// `HBR-1629` message template.
pub const DEVICE_SPEEDSCOPE_PROFILE_INVALID: u16 = 1629;
/// The message template of `HBR-1629` from the registry.
pub const DEVICE_SPEEDSCOPE_PROFILE_INVALID_MESSAGE: &str =
    "the speedscope profile does not validate: {detail}";

/// `HBR-1630` message template.
pub const DEVICE_HOT_RELOAD_DEVICE_REFUSED: u16 = 1630;
/// The message template of `HBR-1630` from the registry.
pub const DEVICE_HOT_RELOAD_DEVICE_REFUSED_MESSAGE: &str =
    "hot reload is refused for device destinations: {detail}";

/// `HBR-1631` message template.
pub const DEVICE_HOT_RELOAD_RELEASE_REFUSED: u16 = 1631;
/// The message template of `HBR-1631` from the registry.
pub const DEVICE_HOT_RELOAD_RELEASE_REFUSED_MESSAGE: &str =
    "hot reload is refused for release configurations: {detail}";

/// `HBR-1632` message template.
pub const DEVICE_HOT_RELOAD_PROTOCOL_INVALID: u16 = 1632;
/// The message template of `HBR-1632` from the registry.
pub const DEVICE_HOT_RELOAD_PROTOCOL_INVALID_MESSAGE: &str =
    "the hot-reload protocol message does not read: {detail}";

/// `HBR-1633` message template.
pub const DEVICE_HOT_RELOAD_AGENT_REFUSED: u16 = 1633;
/// The message template of `HBR-1633` from the registry.
pub const DEVICE_HOT_RELOAD_AGENT_REFUSED_MESSAGE: &str =
    "the hot-reload agent refused the delivery: {detail}";

/// `HBR-1634` message template.
pub const DEVICE_HOT_RELOAD_RECOMPILE_FAILED: u16 = 1634;
/// The message template of `HBR-1634` from the registry.
pub const DEVICE_HOT_RELOAD_RECOMPILE_FAILED_MESSAGE: &str =
    "the replacement dylib recompile failed: {detail}";

/// `HBR-1701` message template.
pub const TEST_TEST_XCTESTRUN_UNREADABLE: u16 = 1701;
/// The message template of `HBR-1701` from the registry.
pub const TEST_TEST_XCTESTRUN_UNREADABLE_MESSAGE: &str =
    "the .xctestrun document does not read: {detail}";

/// `HBR-1702` message template.
pub const TEST_TEST_XCTESTRUN_INVALID: u16 = 1702;
/// The message template of `HBR-1702` from the registry.
pub const TEST_TEST_XCTESTRUN_INVALID_MESSAGE: &str =
    "the .xctestrun document is invalid: {detail}";

/// `HBR-1703` message template.
pub const TEST_TEST_TARGET_INVALID: u16 = 1703;
/// The message template of `HBR-1703` from the registry.
pub const TEST_TEST_TARGET_INVALID_MESSAGE: &str = "the test bundle target is invalid: {detail}";

/// `HBR-1704` message template.
pub const TEST_TEST_CASE_FAILED: u16 = 1704;
/// The message template of `HBR-1704` from the registry.
pub const TEST_TEST_CASE_FAILED_MESSAGE: &str = "the test case failed: {detail}";

/// `HBR-1705` message template.
pub const TEST_TEST_RESULTS_UNREADABLE: u16 = 1705;
/// The message template of `HBR-1705` from the registry.
pub const TEST_TEST_RESULTS_UNREADABLE_MESSAGE: &str =
    "the test results output does not read: {detail}";

/// `HBR-1706` message template.
pub const TEST_TEST_EXECUTION_UNAVAILABLE: u16 = 1706;
/// The message template of `HBR-1706` from the registry.
pub const TEST_TEST_EXECUTION_UNAVAILABLE_MESSAGE: &str =
    "the test execution delegation cannot run on this host: {detail}";

/// `HBR-1707` message template.
pub const TEST_TEST_EXECUTION_FAILED: u16 = 1707;
/// The message template of `HBR-1707` from the registry.
pub const TEST_TEST_EXECUTION_FAILED_MESSAGE: &str =
    "the test execution failed (exit {exit}): {detail}";

/// `HBR-1708` message template.
pub const TEST_TEST_RUNNER_ASSEMBLY_FAILED: u16 = 1708;
/// The message template of `HBR-1708` from the registry.
pub const TEST_TEST_RUNNER_ASSEMBLY_FAILED_MESSAGE: &str =
    "the UI test runner assembly failed: {detail}";

/// `HBR-1709` message template.
pub const TEST_TEST_SELECTION_CONFLICT: u16 = 1709;
/// The message template of `HBR-1709` from the registry.
pub const TEST_TEST_SELECTION_CONFLICT_MESSAGE: &str =
    "the test selection is contradictory: {detail}";

/// `HBR-1710` message template.
pub const TEST_TEST_STREAM_VERSION_UNKNOWN: u16 = 1710;
/// The message template of `HBR-1710` from the registry.
pub const TEST_TEST_STREAM_VERSION_UNKNOWN_MESSAGE: &str =
    "the swift-testing stream version is unsupported: {detail}";

/// `HBR-1711` message template.
pub const TEST_TEST_STREAM_UNREADABLE: u16 = 1711;
/// The message template of `HBR-1711` from the registry.
pub const TEST_TEST_STREAM_UNREADABLE_MESSAGE: &str =
    "the swift-testing stream does not read: {detail}";

/// `HBR-1712` message template.
pub const TEST_TEST_SHARD_PLAN_INVALID: u16 = 1712;
/// The message template of `HBR-1712` from the registry.
pub const TEST_TEST_SHARD_PLAN_INVALID_MESSAGE: &str = "the shard plan is invalid: {detail}";

/// `HBR-1713` message template.
pub const TEST_TEST_AFFECTED_GRAPH_INVALID: u16 = 1713;
/// The message template of `HBR-1713` from the registry.
pub const TEST_TEST_AFFECTED_GRAPH_INVALID_MESSAGE: &str =
    "the affected selection's graph is invalid: {detail}";

/// `HBR-1714` message template.
pub const TEST_TEST_RETRY_POLICY_INVALID: u16 = 1714;
/// The message template of `HBR-1714` from the registry.
pub const TEST_TEST_RETRY_POLICY_INVALID_MESSAGE: &str = "the retry policy is invalid: {detail}";

/// `HBR-1715` message template.
pub const TEST_TEST_TIME_LIMIT_EXCEEDED: u16 = 1715;
/// The message template of `HBR-1715` from the registry.
pub const TEST_TEST_TIME_LIMIT_EXCEEDED_MESSAGE: &str =
    "the test case exceeded its declared time limit: {detail}";

/// `HBR-1716` message template.
pub const TEST_TEST_COVERAGE_EXPORT_UNREADABLE: u16 = 1716;
/// The message template of `HBR-1716` from the registry.
pub const TEST_TEST_COVERAGE_EXPORT_UNREADABLE_MESSAGE: &str =
    "the coverage export does not read: {detail}";

/// `HBR-1717` message template.
pub const TEST_TEST_COVERAGE_THRESHOLD_UNMET: u16 = 1717;
/// The message template of `HBR-1717` from the registry.
pub const TEST_TEST_COVERAGE_THRESHOLD_UNMET_MESSAGE: &str =
    "the coverage summary is below the policy threshold: {detail}";

/// `HBR-1718` message template.
pub const TEST_TEST_SANITIZER_EXCLUSION: u16 = 1718;
/// The message template of `HBR-1718` from the registry.
pub const TEST_TEST_SANITIZER_EXCLUSION_MESSAGE: &str =
    "the sanitizer combination is not supported: {detail}";

/// `HBR-1719` message template.
pub const TEST_TEST_SANITIZER_SDK_UNKNOWN: u16 = 1719;
/// The message template of `HBR-1719` from the registry.
pub const TEST_TEST_SANITIZER_SDK_UNKNOWN_MESSAGE: &str =
    "the SDK does not name a sanitizer runtime component: {detail}";

/// `HBR-1720` message template.
pub const TEST_TEST_SANITIZER_RUNTIME_MISSING: u16 = 1720;
/// The message template of `HBR-1720` from the registry.
pub const TEST_TEST_SANITIZER_RUNTIME_MISSING_MESSAGE: &str =
    "the sanitizer runtime is missing from the toolchain: {detail}";

/// `HBR-1721` message template.
pub const TEST_TEST_DIFF_UNREADABLE: u16 = 1721;
/// The message template of `HBR-1721` from the registry.
pub const TEST_TEST_DIFF_UNREADABLE_MESSAGE: &str = "the unified diff does not read: {detail}";

/// `HBR-1722` message template.
pub const TEST_TEST_REPORT_UNREADABLE: u16 = 1722;
/// The message template of `HBR-1722` from the registry.
pub const TEST_TEST_REPORT_UNREADABLE_MESSAGE: &str = "the test report does not read: {detail}";

/// `HBR-1723` message template.
pub const TEST_TEST_HISTORY_UNREADABLE: u16 = 1723;
/// The message template of `HBR-1723` from the registry.
pub const TEST_TEST_HISTORY_UNREADABLE_MESSAGE: &str = "the test history does not read: {detail}";

/// `HBR-1724` message template.
pub const TEST_TEST_XCRESULT_SUMMARY_UNREADABLE: u16 = 1724;
/// The message template of `HBR-1724` from the registry.
pub const TEST_TEST_XCRESULT_SUMMARY_UNREADABLE_MESSAGE: &str =
    "the xcresult summary does not read: {detail}";

/// `HBR-1801` message template.
pub const DAEMON_DAEMON_PROTOCOL_MISMATCH: u16 = 1801;
/// The message template of `HBR-1801` from the registry.
pub const DAEMON_DAEMON_PROTOCOL_MISMATCH_MESSAGE: &str =
    "daemon protocol version mismatch: client {client_version}, server {server_version}";

/// `HBR-1802` message template.
pub const DAEMON_DAEMON_LOCK_HELD: u16 = 1802;
/// The message template of `HBR-1802` from the registry.
pub const DAEMON_DAEMON_LOCK_HELD_MESSAGE: &str =
    "another daemon instance holds the single-instance lock: {detail}";

/// `HBR-1803` message template.
pub const DAEMON_DAEMON_PEER_REFUSED: u16 = 1803;
/// The message template of `HBR-1803` from the registry.
pub const DAEMON_DAEMON_PEER_REFUSED_MESSAGE: &str =
    "connection refused: peer uid {peer_uid} is not the daemon owner uid {owner_uid}";

/// `HBR-1804` message template.
pub const DAEMON_DAEMON_FRAME_INVALID: u16 = 1804;
/// The message template of `HBR-1804` from the registry.
pub const DAEMON_DAEMON_FRAME_INVALID_MESSAGE: &str = "protocol frame invalid: {detail}";

/// `HBR-1805` message template.
pub const DAEMON_DAEMON_SPAWN_FAILED: u16 = 1805;
/// The message template of `HBR-1805` from the registry.
pub const DAEMON_DAEMON_SPAWN_FAILED_MESSAGE: &str = "daemon spawn failed: {detail}";

/// `HBR-1806` message template.
pub const DAEMON_DAEMON_BUILD_HOST_FAILED: u16 = 1806;
/// The message template of `HBR-1806` from the registry.
pub const DAEMON_DAEMON_BUILD_HOST_FAILED_MESSAGE: &str = "daemon build host failed: {detail}";

/// `HBR-1807` message template.
pub const DAEMON_DAEMON_STATE_INVALID: u16 = 1807;
/// The message template of `HBR-1807` from the registry.
pub const DAEMON_DAEMON_STATE_INVALID_MESSAGE: &str = "daemon warm state invalid: {detail}";

/// `HBR-1808` message template.
pub const DAEMON_DAEMON_UNAVAILABLE: u16 = 1808;
/// The message template of `HBR-1808` from the registry.
pub const DAEMON_DAEMON_UNAVAILABLE_MESSAGE: &str = "daemon unavailable: {detail}";

/// `HBR-1809` message template.
pub const DAEMON_DAEMON_WATCH_OVERFLOW: u16 = 1809;
/// The message template of `HBR-1809` from the registry.
pub const DAEMON_DAEMON_WATCH_OVERFLOW_MESSAGE: &str =
    "watcher overflow or dropped events: a full stat revalidation is forced, never a stale build";

/// `HBR-1810` message template.
pub const DAEMON_DAEMON_WATCH_FAILED: u16 = 1810;
/// The message template of `HBR-1810` from the registry.
pub const DAEMON_DAEMON_WATCH_FAILED_MESSAGE: &str = "watcher could not watch the repo: {detail}";

/// `HBR-1901` message template.
pub const REMOTE_REMOTE_BACKEND_UNREACHABLE: u16 = 1901;
/// The message template of `HBR-1901` from the registry.
pub const REMOTE_REMOTE_BACKEND_UNREACHABLE_MESSAGE: &str =
    "the remote cache backend is unreachable: {detail}";

/// `HBR-1902` message template.
pub const REMOTE_REMOTE_DIGEST_MISMATCH: u16 = 1902;
/// The message template of `HBR-1902` from the registry.
pub const REMOTE_REMOTE_DIGEST_MISMATCH_MESSAGE: &str =
    "the fetched blob does not match its digest: {detail}";

/// `HBR-1903` message template.
pub const REMOTE_REMOTE_RESPONSE_INVALID: u16 = 1903;
/// The message template of `HBR-1903` from the registry.
pub const REMOTE_REMOTE_RESPONSE_INVALID_MESSAGE: &str =
    "the remote cache backend sent an invalid response: {detail}";

/// `HBR-1904` message template.
pub const REMOTE_REMOTE_DIGEST_MAP_INVALID: u16 = 1904;
/// The message template of `HBR-1904` from the registry.
pub const REMOTE_REMOTE_DIGEST_MAP_INVALID_MESSAGE: &str =
    "the persisted digest mapping does not read: {detail}";

/// `HBR-1905` message template.
pub const REMOTE_REMOTE_DIGEST_NEGOTIATION_EMPTY: u16 = 1905;
/// The message template of `HBR-1905` from the registry.
pub const REMOTE_REMOTE_DIGEST_NEGOTIATION_EMPTY_MESSAGE: &str =
    "the server advertised no digest function hobereau speaks: {detail}";

/// `HBR-1906` message template.
pub const REMOTE_REMOTE_STORE_FAILED: u16 = 1906;
/// The message template of `HBR-1906` from the registry.
pub const REMOTE_REMOTE_STORE_FAILED_MESSAGE: &str =
    "the local content store failed during a remote cache exchange: {detail}";

/// `HBR-1907` message template.
pub const REMOTE_REMOTE_WRITE_REFUSED: u16 = 1907;
/// The message template of `HBR-1907` from the registry.
pub const REMOTE_REMOTE_WRITE_REFUSED_MESSAGE: &str =
    "the remote cache write was refused by the cache policy: {detail}";

/// `HBR-1908` message template.
pub const REMOTE_REMOTE_WRITER_SIGNATURE_INVALID: u16 = 1908;
/// The message template of `HBR-1908` from the registry.
pub const REMOTE_REMOTE_WRITER_SIGNATURE_INVALID_MESSAGE: &str =
    "the action-result writer signature does not verify: {detail}";

/// `HBR-1909` message template.
pub const REMOTE_REMOTE_POISONING_SUSPECT: u16 = 1909;
/// The message template of `HBR-1909` from the registry.
pub const REMOTE_REMOTE_POISONING_SUSPECT_MESSAGE: &str =
    "an action-result entry was ignored as a poisoning suspect: {detail}";

/// `HBR-1910` message template.
pub const REMOTE_REMOTE_AUTH_INVALID: u16 = 1910;
/// The message template of `HBR-1910` from the registry.
pub const REMOTE_REMOTE_AUTH_INVALID_MESSAGE: &str =
    "the remote cache credential was refused: {detail}";

/// `HBR-1911` message template.
pub const REMOTE_REMOTE_METADATA_AUDIT_FAILED: u16 = 1911;
/// The message template of `HBR-1911` from the registry.
pub const REMOTE_REMOTE_METADATA_AUDIT_FAILED_MESSAGE: &str =
    "the uploaded metadata failed the audit: {detail}";

/// `HBR-1912` message template.
pub const REMOTE_REMOTE_ENTRY_FOREIGN_NAMESPACE: u16 = 1912;
/// The message template of `HBR-1912` from the registry.
pub const REMOTE_REMOTE_ENTRY_FOREIGN_NAMESPACE_MESSAGE: &str =
    "the action-result entry names a foreign namespace: {detail}";

/// `HBR-1913` message template.
pub const REMOTE_REMOTE_EXEC_FAILED: u16 = 1913;
/// The message template of `HBR-1913` from the registry.
pub const REMOTE_REMOTE_EXEC_FAILED_MESSAGE: &str = "the remote execution failed: {detail}";

/// `HBR-1914` message template.
pub const REMOTE_REMOTE_FALLBACK_LOCAL: u16 = 1914;
/// The message template of `HBR-1914` from the registry.
pub const REMOTE_REMOTE_FALLBACK_LOCAL_MESSAGE: &str =
    "the action fell back to local execution: {detail}";

/// `HBR-1915` message template.
pub const REMOTE_REMOTE_WORKER_UNAVAILABLE: u16 = 1915;
/// The message template of `HBR-1915` from the registry.
pub const REMOTE_REMOTE_WORKER_UNAVAILABLE_MESSAGE: &str =
    "no remote worker advertises the fingerprints the action requires: {detail}";

/// `HBR-1916` message template.
pub const REMOTE_WORKER_FINGERPRINT_MISMATCH: u16 = 1916;
/// The message template of `HBR-1916` from the registry.
pub const REMOTE_WORKER_FINGERPRINT_MISMATCH_MESSAGE: &str =
    "the worker agent rejected the action: {detail}";

/// `HBR-1917` message template.
pub const REMOTE_WORKER_PROBE_FAILED: u16 = 1917;
/// The message template of `HBR-1917` from the registry.
pub const REMOTE_WORKER_PROBE_FAILED_MESSAGE: &str =
    "the worker agent could not fingerprint its host: {detail}";

/// `HBR-1918` message template.
pub const REMOTE_WORKER_SANDBOX_ESCAPE: u16 = 1918;
/// The message template of `HBR-1918` from the registry.
pub const REMOTE_WORKER_SANDBOX_ESCAPE_MESSAGE: &str =
    "the action names a path outside the worker sandbox: {detail}";

/// `HBR-1919` message template.
pub const REMOTE_WORKER_SANDBOX_FAILED: u16 = 1919;
/// The message template of `HBR-1919` from the registry.
pub const REMOTE_WORKER_SANDBOX_FAILED_MESSAGE: &str =
    "the ephemeral sandbox could not be created or removed: {detail}";

/// `HBR-1920` message template.
pub const REMOTE_WORKER_IMAGE_RECIPE_INVALID: u16 = 1920;
/// The message template of `HBR-1920` from the registry.
pub const REMOTE_WORKER_IMAGE_RECIPE_INVALID_MESSAGE: &str =
    "the worker image's declared fingerprint manifest is invalid: {detail}";

/// `HBR-1921` message template.
pub const REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH: u16 = 1921;
/// The message template of `HBR-1921` from the registry.
pub const REMOTE_WORKER_IMAGE_FINGERPRINT_MISMATCH_MESSAGE: &str =
    "the worker image's probe fingerprint does not equal the declared one: {detail}";

/// `HBR-1922` message template.
pub const REMOTE_POOL_WORKER_START_FAILED: u16 = 1922;
/// The message template of `HBR-1922` from the registry.
pub const REMOTE_POOL_WORKER_START_FAILED_MESSAGE: &str =
    "the pool could not start a worker for the decided fingerprint: {detail}";

/// `HBR-1923` message template.
pub const REMOTE_POOL_WORKER_RETIRE_FAILED: u16 = 1923;
/// The message template of `HBR-1923` from the registry.
pub const REMOTE_POOL_WORKER_RETIRE_FAILED_MESSAGE: &str =
    "the pool could not retire a serving worker: {detail}";

/// `HBR-2001` message template.
pub const CASPROXY_CASPROXY_VERSION_UNKNOWN: u16 = 2001;
/// The message template of `HBR-2001` from the registry.
pub const CASPROXY_CASPROXY_VERSION_UNKNOWN_MESSAGE: &str =
    "the proxy rejected an unknown protocol version: {version}";

/// `HBR-2002` message template.
pub const CASPROXY_CASPROXY_FRAME_MALFORMED: u16 = 2002;
/// The message template of `HBR-2002` from the registry.
pub const CASPROXY_CASPROXY_FRAME_MALFORMED_MESSAGE: &str =
    "the proxy received a malformed frame: {detail}";

/// `HBR-2003` message template.
pub const CASPROXY_CASPROXY_STORE_FAILED: u16 = 2003;
/// The message template of `HBR-2003` from the registry.
pub const CASPROXY_CASPROXY_STORE_FAILED_MESSAGE: &str =
    "the proxy's backing store failed: {detail}";

/// `HBR-2004` message template.
pub const CASPROXY_CASPROXY_QUOTA_EXCEEDED: u16 = 2004;
/// The message template of `HBR-2004` from the registry.
pub const CASPROXY_CASPROXY_QUOTA_EXCEEDED_MESSAGE: &str =
    "the proxy refused a put over the quota: {projected_bytes}/{max_bytes} bytes";

/// `HBR-2005` message template.
pub const CASPROXY_CASPROXY_DIGEST_MISMATCH: u16 = 2005;
/// The message template of `HBR-2005` from the registry.
pub const CASPROXY_CASPROXY_DIGEST_MISMATCH_MESSAGE: &str =
    "the uploaded blob does not hash to the digest it names: {detail}";

/// `HBR-2007` message template.
pub const CASPROXY_CASPROXY_WRITE_UNAUTHENTICATED: u16 = 2007;
/// The message template of `HBR-2007` from the registry.
pub const CASPROXY_CASPROXY_WRITE_UNAUTHENTICATED_MESSAGE: &str =
    "the server refused an unauthenticated write: {detail}";

/// `HBR-2008` message template.
pub const CASPROXY_CASPROXY_TOKEN_INVALID: u16 = 2008;
/// The message template of `HBR-2008` from the registry.
pub const CASPROXY_CASPROXY_TOKEN_INVALID_MESSAGE: &str =
    "the server refused the presented credential: {detail}";

/// `HBR-2101` message template.
pub const BSP_BSP_WORKSPACE_UNSUPPORTED: u16 = 2101;
/// The message template of `HBR-2101` from the registry.
pub const BSP_BSP_WORKSPACE_UNSUPPORTED_MESSAGE: &str =
    "the workspace root carries no importable project: {detail}";

/// `HBR-2102` message template.
pub const BSP_BSP_TARGET_UNKNOWN: u16 = 2102;
/// The message template of `HBR-2102` from the registry.
pub const BSP_BSP_TARGET_UNKNOWN_MESSAGE: &str =
    "the named build target is not in the workspace: {detail}";

/// `HBR-2103` message template.
pub const BSP_BSP_SOURCE_UNKNOWN: u16 = 2103;
/// The message template of `HBR-2103` from the registry.
pub const BSP_BSP_SOURCE_UNKNOWN_MESSAGE: &str = "the file maps to no build target: {detail}";

/// `HBR-2104` message template.
pub const BSP_BSP_OPTIONS_PLAN_FAILED: u16 = 2104;
/// The message template of `HBR-2104` from the registry.
pub const BSP_BSP_OPTIONS_PLAN_FAILED_MESSAGE: &str =
    "the build settings synthesis failed: {detail}";

/// `HBR-2105` message template.
pub const BSP_BSP_PROTOCOL_INVALID: u16 = 2105;
/// The message template of `HBR-2105` from the registry.
pub const BSP_BSP_PROTOCOL_INVALID_MESSAGE: &str = "the request is malformed: {detail}";

/// `HBR-2106` message template.
pub const BSP_BSP_DISCOVERY_WRITE_FAILED: u16 = 2106;
/// The message template of `HBR-2106` from the registry.
pub const BSP_BSP_DISCOVERY_WRITE_FAILED_MESSAGE: &str =
    "the discovery file write failed: {detail}";

/// `HBR-2107` message template.
pub const BSP_BSP_COMPDB_INVALID: u16 = 2107;
/// The message template of `HBR-2107` from the registry.
pub const BSP_BSP_COMPDB_INVALID_MESSAGE: &str = "the compilation database is invalid: {detail}";

/// `HBR-2108` message template.
pub const BSP_BSP_JOURNAL_UNREADABLE: u16 = 2108;
/// The message template of `HBR-2108` from the registry.
pub const BSP_BSP_JOURNAL_UNREADABLE_MESSAGE: &str = "the journal feed does not read: {detail}";

/// `HBR-2109` message template.
pub const BSP_BSP_REPLAY_MISMATCH: u16 = 2109;
/// The message template of `HBR-2109` from the registry.
pub const BSP_BSP_REPLAY_MISMATCH_MESSAGE: &str =
    "the replay diverged from the recording: {detail}";

/// `HBR-2110` message template.
pub const BSP_BSP_DAEMON_BUILD_FAILED: u16 = 2110;
/// The message template of `HBR-2110` from the registry.
pub const BSP_BSP_DAEMON_BUILD_FAILED_MESSAGE: &str = "the daemon-hosted build failed: {detail}";

/// `HBR-2201` message template.
pub const PLUGIN_PLUGIN_MANIFEST_INVALID: u16 = 2201;
/// The message template of `HBR-2201` from the registry.
pub const PLUGIN_PLUGIN_MANIFEST_INVALID_MESSAGE: &str = "plugin declaration is invalid: {detail}";

/// `HBR-2202` message template.
pub const PLUGIN_PLUGIN_DIGEST_MISMATCH: u16 = 2202;
/// The message template of `HBR-2202` from the registry.
pub const PLUGIN_PLUGIN_DIGEST_MISMATCH_MESSAGE: &str =
    "plugin {plugin} binary digest {actual} differs from the pinned digest {expected}";

/// `HBR-2203` message template.
pub const PLUGIN_PLUGIN_PROTOCOL_VERSION: u16 = 2203;
/// The message template of `HBR-2203` from the registry.
pub const PLUGIN_PLUGIN_PROTOCOL_VERSION_MESSAGE: &str = "plugin {plugin} speaks protocol version {plugin_version}; this build speaks version {host_version}";

/// `HBR-2204` message template.
pub const PLUGIN_PLUGIN_CAPABILITY_UNGRANTED: u16 = 2204;
/// The message template of `HBR-2204` from the registry.
pub const PLUGIN_PLUGIN_CAPABILITY_UNGRANTED_MESSAGE: &str =
    "plugin {plugin} was invoked for capability {capability} but the declaration grants {declared}";

/// `HBR-2205` message template.
pub const PLUGIN_PLUGIN_URL_REFUSED: u16 = 2205;
/// The message template of `HBR-2205` from the registry.
pub const PLUGIN_PLUGIN_URL_REFUSED_MESSAGE: &str =
    "plugin {plugin} url {url} is remote; hobereau never auto-downloads plugins";

/// `HBR-2206` message template.
pub const PLUGIN_PLUGIN_OUTPUT_INVALID: u16 = 2206;
/// The message template of `HBR-2206` from the registry.
pub const PLUGIN_PLUGIN_OUTPUT_INVALID_MESSAGE: &str =
    "plugin {plugin} output does not match the plugin protocol schema: {detail}";

/// `HBR-2207` message template.
pub const PLUGIN_PLUGIN_RUN_FAILED: u16 = 2207;
/// The message template of `HBR-2207` from the registry.
pub const PLUGIN_PLUGIN_RUN_FAILED_MESSAGE: &str =
    "plugin {plugin} failed with exit {exit}: {detail}";

/// `HBR-2208` message template.
pub const PLUGIN_PLUGIN_DIGEST_REQUIRED: u16 = 2208;
/// The message template of `HBR-2208` from the registry.
pub const PLUGIN_PLUGIN_DIGEST_REQUIRED_MESSAGE: &str = "plugin {plugin} declares no digest";

/// `HBR-2209` message template.
pub const PLUGIN_PLUGIN_CONFORMANCE_FAILED: u16 = 2209;
/// The message template of `HBR-2209` from the registry.
pub const PLUGIN_PLUGIN_CONFORMANCE_FAILED_MESSAGE: &str =
    "plugin failed conformance check {check}: {detail}";

/// `HBR-2210` message template.
pub const PLUGIN_PLUGIN_INPUT_UNREADABLE: u16 = 2210;
/// The message template of `HBR-2210` from the registry.
pub const PLUGIN_PLUGIN_INPUT_UNREADABLE_MESSAGE: &str =
    "declared input {path} of plugin {plugin} is unreadable: {detail}";

/// `HBR-2211` message template.
pub const PLUGIN_PLUGIN_LINT_SOURCE_UNREADABLE: u16 = 2211;
/// The message template of `HBR-2211` from the registry.
pub const PLUGIN_PLUGIN_LINT_SOURCE_UNREADABLE_MESSAGE: &str =
    "lint input {path} is unreadable: {detail}";

/// `HBR-2212` message template.
pub const PLUGIN_PLUGIN_LINT_CONFIG_UNREADABLE: u16 = 2212;
/// The message template of `HBR-2212` from the registry.
pub const PLUGIN_PLUGIN_LINT_CONFIG_UNREADABLE_MESSAGE: &str =
    "lint config {path} is unreadable: {detail}";

/// `HBR-2213` message template.
pub const PLUGIN_PLUGIN_LINT_TOOL_UNRESOLVED: u16 = 2213;
/// The message template of `HBR-2213` from the registry.
pub const PLUGIN_PLUGIN_LINT_TOOL_UNRESOLVED_MESSAGE: &str =
    "lint tool binary is unreadable: {detail}";

/// `HBR-2214` message template.
pub const PLUGIN_PLUGIN_LINT_TOOL_RUN_FAILED: u16 = 2214;
/// The message template of `HBR-2214` from the registry.
pub const PLUGIN_PLUGIN_LINT_TOOL_RUN_FAILED_MESSAGE: &str =
    "lint tool {tool} failed with exit {exit}: {detail}";

/// `HBR-2215` message template.
pub const PLUGIN_PLUGIN_LINT_REPORT_INVALID: u16 = 2215;
/// The message template of `HBR-2215` from the registry.
pub const PLUGIN_PLUGIN_LINT_REPORT_INVALID_MESSAGE: &str =
    "lint report from {tool} does not parse: {detail}";

/// `HBR-2216` message template.
pub const PLUGIN_PLUGIN_LINT_FINDING: u16 = 2216;
/// The message template of `HBR-2216` from the registry.
pub const PLUGIN_PLUGIN_LINT_FINDING_MESSAGE: &str = "lint finding from {tool}: {detail}";

/// `HBR-2217` message template.
pub const PLUGIN_PLUGIN_LINT_FMT_WRITE_FAILED: u16 = 2217;
/// The message template of `HBR-2217` from the registry.
pub const PLUGIN_PLUGIN_LINT_FMT_WRITE_FAILED_MESSAGE: &str =
    "fmt write for {path} failed: {detail}";

/// `HBR-2218` message template.
pub const PLUGIN_PLUGIN_LINT_BASELINE_UNREADABLE: u16 = 2218;
/// The message template of `HBR-2218` from the registry.
pub const PLUGIN_PLUGIN_LINT_BASELINE_UNREADABLE_MESSAGE: &str =
    "lint baseline is unreadable: {detail}";

/// `HBR-2219` message template.
pub const PLUGIN_PLUGIN_LINT_CHANGED_FILES_REFUSED: u16 = 2219;
/// The message template of `HBR-2219` from the registry.
pub const PLUGIN_PLUGIN_LINT_CHANGED_FILES_REFUSED_MESSAGE: &str =
    "the changed-files consult refused: {detail}";

/// `HBR-2301` message template.
pub const TUI_TUI_JOURNAL_UNREADABLE: u16 = 2301;
/// The message template of `HBR-2301` from the registry.
pub const TUI_TUI_JOURNAL_UNREADABLE_MESSAGE: &str = "the tui journal feed does not read: {detail}";

/// `HBR-2302` message template.
pub const TUI_TUI_TERMINAL_FAILED: u16 = 2302;
/// The message template of `HBR-2302` from the registry.
pub const TUI_TUI_TERMINAL_FAILED_MESSAGE: &str = "the terminal session failed: {detail}";

/// `HBR-2303` message template.
pub const TUI_TUI_ATTACH_FAILED: u16 = 2303;
/// The message template of `HBR-2303` from the registry.
pub const TUI_TUI_ATTACH_FAILED_MESSAGE: &str = "the daemon attach failed: {detail}";

/// `HBR-2304` message template.
pub const TUI_TUI_SPEED_INVALID: u16 = 2304;
/// The message template of `HBR-2304` from the registry.
pub const TUI_TUI_SPEED_INVALID_MESSAGE: &str =
    "the replay speed is not a positive number: {speed}";

/// `HBR-2305` message template.
pub const TUI_TUI_MODE_INVALID: u16 = 2305;
/// The message template of `HBR-2305` from the registry.
pub const TUI_TUI_MODE_INVALID_MESSAGE: &str = "the progress mode is unknown: {text}";

/// `HBR-2306` message template.
pub const TUI_TUI_TBD_INDEX_UNREADABLE: u16 = 2306;
/// The message template of `HBR-2306` from the registry.
pub const TUI_TUI_TBD_INDEX_UNREADABLE_MESSAGE: &str =
    "the SDK tbd export index does not read: {detail}";

/// `HBR-2307` message template.
pub const TUI_TUI_BASELINE_UNREADABLE: u16 = 2307;
/// The message template of `HBR-2307` from the registry.
pub const TUI_TUI_BASELINE_UNREADABLE_MESSAGE: &str =
    "the warnings baseline does not read: {detail}";

/// `HBR-2401` message template.
pub const MCP_MCP_PROTOCOL_INVALID: u16 = 2401;
/// The message template of `HBR-2401` from the registry.
pub const MCP_MCP_PROTOCOL_INVALID_MESSAGE: &str = "the MCP envelope is malformed: {detail}";

/// `HBR-2402` message template.
pub const MCP_MCP_TOOL_DENIED: u16 = 2402;
/// The message template of `HBR-2402` from the registry.
pub const MCP_MCP_TOOL_DENIED_MESSAGE: &str =
    "the write-capable tool {tool} is not enabled: {detail}";

/// `HBR-2403` message template.
pub const MCP_MCP_TOOL_UNKNOWN: u16 = 2403;
/// The message template of `HBR-2403` from the registry.
pub const MCP_MCP_TOOL_UNKNOWN_MESSAGE: &str = "the named tool is not served: {detail}";

/// `HBR-2404` message template.
pub const MCP_MCP_PATH_OUTSIDE_ROOT: u16 = 2404;
/// The message template of `HBR-2404` from the registry.
pub const MCP_MCP_PATH_OUTSIDE_ROOT_MESSAGE: &str =
    "the path escapes the workspace sandbox: {detail}";

/// `HBR-2405` message template.
pub const MCP_MCP_JOURNAL_UNREADABLE: u16 = 2405;
/// The message template of `HBR-2405` from the registry.
pub const MCP_MCP_JOURNAL_UNREADABLE_MESSAGE: &str = "the journal is unreadable: {detail}";

/// `HBR-2406` message template.
pub const MCP_MCP_DEVICE_UNAVAILABLE: u16 = 2406;
/// The message template of `HBR-2406` from the registry.
pub const MCP_MCP_DEVICE_UNAVAILABLE_MESSAGE: &str = "no device or simulator answers: {detail}";

/// `HBR-2407` message template.
pub const MCP_MCP_BUILD_LAUNCH_FAILED: u16 = 2407;
/// The message template of `HBR-2407` from the registry.
pub const MCP_MCP_BUILD_LAUNCH_FAILED_MESSAGE: &str = "the build failed to launch: {detail}";

/// `HBR-2408` message template.
pub const MCP_MCP_CONFIG_INVALID: u16 = 2408;
/// The message template of `HBR-2408` from the registry.
pub const MCP_MCP_CONFIG_INVALID_MESSAGE: &str = "the MCP config is malformed: {detail}";

/// `HBR-2409` message template.
pub const MCP_MCP_PARAMS_INVALID: u16 = 2409;
/// The message template of `HBR-2409` from the registry.
pub const MCP_MCP_PARAMS_INVALID_MESSAGE: &str = "the tool input is invalid: {detail}";

/// `HBR-2410` message template.
pub const MCP_MCP_RESOURCE_UNKNOWN: u16 = 2410;
/// The message template of `HBR-2410` from the registry.
pub const MCP_MCP_RESOURCE_UNKNOWN_MESSAGE: &str = "the named resource does not exist: {detail}";

/// `HBR-2501` message template.
pub const XCODEGEN_XCODEGEN_SHAPE_REFUSED: u16 = 2501;
/// The message template of `HBR-2501` from the registry.
pub const XCODEGEN_XCODEGEN_SHAPE_REFUSED_MESSAGE: &str =
    "the project model is not in the generateable shape: {detail}";

/// `HBR-2502` message template.
pub const XCODEGEN_XCODEGEN_CHECK_MISMATCH: u16 = 2502;
/// The message template of `HBR-2502` from the registry.
pub const XCODEGEN_XCODEGEN_CHECK_MISMATCH_MESSAGE: &str = "generate --check found drift: {detail}";

/// `HBR-2503` message template.
pub const XCODEGEN_XCODEGEN_EDIT_REFUSED: u16 = 2503;
/// The message template of `HBR-2503` from the registry.
pub const XCODEGEN_XCODEGEN_EDIT_REFUSED_MESSAGE: &str = "the pbxproj edit refused: {detail}";

/// `HBR-2504` message template.
pub const XCODEGEN_XCODEGEN_IDENTITY_COLLISION: u16 = 2504;
/// The message template of `HBR-2504` from the registry.
pub const XCODEGEN_XCODEGEN_IDENTITY_COLLISION_MESSAGE: &str =
    "two objects claim one deterministic object id: {detail}";

/// `HBR-2505` message template.
pub const XCODEGEN_XCODEGEN_COMPAT_FLAG_REFUSED: u16 = 2505;
/// The message template of `HBR-2505` from the registry.
pub const XCODEGEN_XCODEGEN_COMPAT_FLAG_REFUSED_MESSAGE: &str =
    "the xcodebuild shim refuses the flag {detail}";

/// `HBR-2506` message template.
pub const XCODEGEN_XCODEGEN_COMPAT_INVOCATION_INCOMPLETE: u16 = 2506;
/// The message template of `HBR-2506` from the registry.
pub const XCODEGEN_XCODEGEN_COMPAT_INVOCATION_INCOMPLETE_MESSAGE: &str =
    "the xcodebuild invocation is incomplete: {detail}";

/// `HBR-2507` message template.
pub const XCODEGEN_XCODEGEN_COMPAT_PROJECT_REFUSED: u16 = 2507;
/// The message template of `HBR-2507` from the registry.
pub const XCODEGEN_XCODEGEN_COMPAT_PROJECT_REFUSED_MESSAGE: &str =
    "the xcodebuild shim cannot lower the named project surface: {detail}";

/// `HBR-2601` message template.
pub const SDK_SDK_XAR_MALFORMED: u16 = 2601;
/// The message template of `HBR-2601` from the registry.
pub const SDK_SDK_XAR_MALFORMED_MESSAGE: &str =
    "the archive's xar container is malformed: {detail}";

/// `HBR-2602` message template.
pub const SDK_SDK_PAYLOAD_ENCODING_UNKNOWN: u16 = 2602;
/// The message template of `HBR-2602` from the registry.
pub const SDK_SDK_PAYLOAD_ENCODING_UNKNOWN_MESSAGE: &str =
    "the xip payload entry uses an encoding the importer does not decode: {encoding}";

/// `HBR-2603` message template.
pub const SDK_SDK_PAYLOAD_CORRUPT: u16 = 2603;
/// The message template of `HBR-2603` from the registry.
pub const SDK_SDK_PAYLOAD_CORRUPT_MESSAGE: &str = "the pbzx payload failed to decode: {detail}";

/// `HBR-2604` message template.
pub const SDK_SDK_CPIO_MALFORMED: u16 = 2604;
/// The message template of `HBR-2604` from the registry.
pub const SDK_SDK_CPIO_MALFORMED_MESSAGE: &str =
    "the payload's cpio archive is malformed: {detail}";

/// `HBR-2605` message template.
pub const SDK_SDK_IMPORT_REFUSED: u16 = 2605;
/// The message template of `HBR-2605` from the registry.
pub const SDK_SDK_IMPORT_REFUSED_MESSAGE: &str =
    "the archive is not an Xcode or SDK archive the importer accepts: {detail}";

/// `HBR-2606` message template.
pub const SDK_SDK_PAIR_UNSUPPORTED: u16 = 2606;
/// The message template of `HBR-2606` from the registry.
pub const SDK_SDK_PAIR_UNSUPPORTED_MESSAGE: &str =
    "the (Swift, SDK) pair is not in ADR-0031's supported matrix: {detail}";

/// `HBR-2607` message template.
pub const SDK_SDK_EXTRACT_FAILED: u16 = 2607;
/// The message template of `HBR-2607` from the registry.
pub const SDK_SDK_EXTRACT_FAILED_MESSAGE: &str =
    "the SDK extraction failed to write the tree: {detail}";

/// `HBR-2608` message template.
pub const SDK_SDK_CROSS_COMPILE_FAILED: u16 = 2608;
/// The message template of `HBR-2608` from the registry.
pub const SDK_SDK_CROSS_COMPILE_FAILED_MESSAGE: &str = "the cross-compile action failed: {detail}";

/// `HBR-2609` message template.
pub const SDK_SDK_SWIFT_RESOURCE_DIR_INVALID: u16 = 2609;
/// The message template of `HBR-2609` from the registry.
pub const SDK_SDK_SWIFT_RESOURCE_DIR_INVALID_MESSAGE: &str =
    "the Darwin Swift resource directory is not usable: {detail}";

/// `HBR-2701` message template.
pub const BENCH_LEDGER_INVALID: u16 = 2701;
/// The message template of `HBR-2701` from the registry.
pub const BENCH_LEDGER_INVALID_MESSAGE: &str = "bench ledger invalid at {path}: {detail}";

/// `HBR-2702` message template.
pub const BENCH_CLAIM_UNBACKED: u16 = 2702;
/// The message template of `HBR-2702` from the registry.
pub const BENCH_CLAIM_UNBACKED_MESSAGE: &str =
    "claim is not backed by a script and a ledger row: {claim}: {detail}";

/// `HBR-2703` message template.
pub const BENCH_SCENARIO_UNSCRIPTED: u16 = 2703;
/// The message template of `HBR-2703` from the registry.
pub const BENCH_SCENARIO_UNSCRIPTED_MESSAGE: &str =
    "scenario is not scripted: {scenario} at {path}: {detail}";

/// `HBR-2704` message template.
pub const BENCH_STAMP_MISSING: u16 = 2704;
/// The message template of `HBR-2704` from the registry.
pub const BENCH_STAMP_MISSING_MESSAGE: &str =
    "hardware row is missing a stamp: {claim} lacks {field}";

/// `HBR-2705` message template.
pub const BENCH_BASELINE_MISSING: u16 = 2705;
/// The message template of `HBR-2705` from the registry.
pub const BENCH_BASELINE_MISSING_MESSAGE: &str =
    "instruction baseline is missing an entry for {path}";

/// `HBR-2706` message template.
pub const BENCH_INSTRUCTION_REGRESSION: u16 = 2706;
/// The message template of `HBR-2706` from the registry.
pub const BENCH_INSTRUCTION_REGRESSION_MESSAGE: &str = "instruction count regressed: {path} {observed} vs baseline {baseline} (+{delta_pct:.1}% > {threshold_pct:.1}% threshold)";

/// `HBR-2707` message template.
pub const BENCH_RUNNER_UNAVAILABLE: u16 = 2707;
/// The message template of `HBR-2707` from the registry.
pub const BENCH_RUNNER_UNAVAILABLE_MESSAGE: &str =
    "measurement runner unavailable: {tool}: {detail}";

/// `HBR-2708` message template.
pub const BENCH_SLO_INVALID: u16 = 2708;
/// The message template of `HBR-2708` from the registry.
pub const BENCH_SLO_INVALID_MESSAGE: &str = "SLO budget file invalid at {path}: {detail}";

/// `HBR-2709` message template.
pub const BENCH_SLO_BUDGET_EXCEEDED: u16 = 2709;
/// The message template of `HBR-2709` from the registry.
pub const BENCH_SLO_BUDGET_EXCEEDED_MESSAGE: &str = "SLO budget exceeded: {id} {observed} vs budget {budget} (+{delta_pct:.1}% > {tolerance_pct:.1}% tolerance)";

/// `HBR-2710` message template.
pub const BENCH_SLO_UNMEASURED: u16 = 2710;
/// The message template of `HBR-2710` from the registry.
pub const BENCH_SLO_UNMEASURED_MESSAGE: &str = "no SLO budget covers claim {claim}: {detail}";

/// `HBR-2711` message template.
pub const BENCH_SLO_RUNNER_MISMATCH: u16 = 2711;
/// The message template of `HBR-2711` from the registry.
pub const BENCH_SLO_RUNNER_MISMATCH_MESSAGE: &str =
    "SLO budget {id} has no ledger row on the pinned runner {runner}: {detail}";

/// `HBR-2712` message template.
pub const BENCH_SLO_SAMPLES_INSUFFICIENT: u16 = 2712;
/// The message template of `HBR-2712` from the registry.
pub const BENCH_SLO_SAMPLES_INSUFFICIENT_MESSAGE: &str =
    "SLO budget {id} needs at least {minimum} samples: {claim} recorded {observed}";

/// `HBR-2713` message template.
pub const BENCH_BISECT_SERIES_INVALID: u16 = 2713;
/// The message template of `HBR-2713` from the registry.
pub const BENCH_BISECT_SERIES_INVALID_MESSAGE: &str = "bisect series invalid: {claim}: {detail}";

/// `HBR-2714` message template.
pub const BENCH_SPEEDUP_UNPINNED: u16 = 2714;
/// The message template of `HBR-2714` from the registry.
pub const BENCH_SPEEDUP_UNPINNED_MESSAGE: &str =
    "published speedup is not backed by a pinned-hardware ledger row: {claim}: {detail}";

/// `HBR-2801` message template.
pub const TRUST_SCRIPT_DENIED: u16 = 2801;
/// The message template of `HBR-2801` from the registry.
pub const TRUST_SCRIPT_DENIED_MESSAGE: &str =
    "script {phase} is denied by default; set {setting} to a permissive mode to enable it";

/// `HBR-2802` message template.
pub const TRUST_SCRIPT_VIOLATION: u16 = 2802;
/// The message template of `HBR-2802` from the registry.
pub const TRUST_SCRIPT_VIOLATION_MESSAGE: &str =
    "sandboxed script {phase} violated the sandbox: {detail}";

/// `HBR-2803` message template.
pub const TRUST_SCRIPT_FAILED: u16 = 2803;
/// The message template of `HBR-2803` from the registry.
pub const TRUST_SCRIPT_FAILED_MESSAGE: &str = "script {phase} failed (exit {exit}): {detail}";

/// `HBR-2804` message template.
pub const TRUST_SCRIPT_REPLAY_FAILED: u16 = 2804;
/// The message template of `HBR-2804` from the registry.
pub const TRUST_SCRIPT_REPLAY_FAILED_MESSAGE: &str =
    "cached script outputs could not be replayed: {detail}";

/// `HBR-2805` message template.
pub const TRUST_TRUST_STORE_CORRUPT: u16 = 2805;
/// The message template of `HBR-2805` from the registry.
pub const TRUST_TRUST_STORE_CORRUPT_MESSAGE: &str = "trust store is corrupt: {detail}";

/// `HBR-2806` message template.
pub const TRUST_PROFILE_REFUSED: u16 = 2806;
/// The message template of `HBR-2806` from the registry.
pub const TRUST_PROFILE_REFUSED_MESSAGE: &str = "sandbox profile refused: {detail}";

/// `HBR-2807` message template.
pub const TRUST_TRUST_MODE_INVALID: u16 = 2807;
/// The message template of `HBR-2807` from the registry.
pub const TRUST_TRUST_MODE_INVALID_MESSAGE: &str =
    "scripts.mode value {value} is not one of deny|declared|trusted";

/// `HBR-2808` message template.
pub const TRUST_SCRIPT_INPUT_UNREADABLE: u16 = 2808;
/// The message template of `HBR-2808` from the registry.
pub const TRUST_SCRIPT_INPUT_UNREADABLE_MESSAGE: &str =
    "declared input {path} of script {phase} is unreadable: {detail}";

/// `HBR-2901` message template.
pub const IMPORT_SWIFT_PLUGIN_TARGET: u16 = 2901;
/// The message template of `HBR-2901` from the registry.
pub const IMPORT_SWIFT_PLUGIN_TARGET_MESSAGE: &str =
    "package target {target} declares a plugin ({capability})";

/// `HBR-2902` message template.
pub const IMPORT_NON_MACOS_PLATFORM: u16 = 2902;
/// The message template of `HBR-2902` from the registry.
pub const IMPORT_NON_MACOS_PLATFORM_MESSAGE: &str =
    "platform {platform} is outside the phase-1 macOS platform model";

/// `HBR-2903` message template.
pub const IMPORT_ASSET_CATALOG: u16 = 2903;
/// The message template of `HBR-2903` from the registry.
pub const IMPORT_ASSET_CATALOG_MESSAGE: &str = "asset catalog {path} requires actool";

/// `HBR-2904` message template.
pub const IMPORT_SIGNING_SETTINGS: u16 = 2904;
/// The message template of `HBR-2904` from the registry.
pub const IMPORT_SIGNING_SETTINGS_MESSAGE: &str =
    "signing setting {key} is set but identity signing is unimplemented";

/// `HBR-2905` message template.
pub const IMPORT_NO_PROJECT: u16 = 2905;
/// The message template of `HBR-2905` from the registry.
pub const IMPORT_NO_PROJECT_MESSAGE: &str =
    "no SwiftPM package, Xcode project or workspace found at {root}";

/// `HBR-2906` message template.
pub const IMPORT_INPUT_UNREADABLE: u16 = 2906;
/// The message template of `HBR-2906` from the registry.
pub const IMPORT_INPUT_UNREADABLE_MESSAGE: &str =
    "project input unreadable during import analysis: {detail}";

/// `HBR-2907` message template.
pub const IMPORT_STORYBOARD_XIB: u16 = 2907;
/// The message template of `HBR-2907` from the registry.
pub const IMPORT_STORYBOARD_XIB_MESSAGE: &str = "storyboard or xib {path} requires ibtool";

/// `HBR-2908` message template.
pub const IMPORT_YAML_CONSTRUCT_UNSUPPORTED: u16 = 2908;
/// The message template of `HBR-2908` from the registry.
pub const IMPORT_YAML_CONSTRUCT_UNSUPPORTED_MESSAGE: &str =
    "project.yml carries a YAML construct outside the supported subset: {detail}";

/// `HBR-2909` message template.
pub const IMPORT_XCODEGEN_KEY_UNSUPPORTED: u16 = 2909;
/// The message template of `HBR-2909` from the registry.
pub const IMPORT_XCODEGEN_KEY_UNSUPPORTED_MESSAGE: &str =
    "project.yml key {key} is outside the lowered XcodeGen subset";

/// `HBR-2910` message template.
pub const IMPORT_XCODEGEN_TARGET_INVALID: u16 = 2910;
/// The message template of `HBR-2910` from the registry.
pub const IMPORT_XCODEGEN_TARGET_INVALID_MESSAGE: &str = "XcodeGen target cannot lower: {detail}";

/// `HBR-2911` message template.
pub const IMPORT_CARTHAGE_XCFRAMEWORK_INVALID: u16 = 2911;
/// The message template of `HBR-2911` from the registry.
pub const IMPORT_CARTHAGE_XCFRAMEWORK_INVALID_MESSAGE: &str =
    "Carthage xcframework cannot lower: {detail}";

/// `HBR-2912` message template.
pub const IMPORT_TUIST_DETECTED: u16 = 2912;
/// The message template of `HBR-2912` from the registry.
pub const IMPORT_TUIST_DETECTED_MESSAGE: &str =
    "Tuist manifest {path} detected; import the project tuist generates";

/// `HBR-3001` message template.
pub const PBXPROJ_PARSE_DEPTH_LIMIT: u16 = 3001;
/// The message template of `HBR-3001` from the registry.
pub const PBXPROJ_PARSE_DEPTH_LIMIT_MESSAGE: &str =
    "document nesting exceeds the {limit}-level parse limit";

/// `HBR-3002` message template.
pub const PBXPROJ_PARSE_SIZE_LIMIT: u16 = 3002;
/// The message template of `HBR-3002` from the registry.
pub const PBXPROJ_PARSE_SIZE_LIMIT_MESSAGE: &str =
    "input of {actual} bytes exceeds the {limit}-byte parse limit";

/// `HBR-3101` message template.
pub const COMPILE_MACRO_PACKAGE_UNTRUSTED: u16 = 3101;
/// The message template of `HBR-3101` from the registry.
pub const COMPILE_MACRO_PACKAGE_UNTRUSTED_MESSAGE: &str = "macro package {package} is not trusted";

/// `HBR-3102` message template.
pub const COMPILE_MULTI_PLATFORM_PLAN_INVALID: u16 = 3102;
/// The message template of `HBR-3102` from the registry.
pub const COMPILE_MULTI_PLATFORM_PLAN_INVALID_MESSAGE: &str =
    "multi-platform compile plan is invalid: {detail}";

/// `HBR-3201` message template.
pub const MODEL_PLATFORM_ARCH_UNSUPPORTED: u16 = 3201;
/// The message template of `HBR-3201` from the registry.
pub const MODEL_PLATFORM_ARCH_UNSUPPORTED_MESSAGE: &str =
    "the {arch} architecture is not supported on {platform}: {detail}";

/// `HBR-3202` message template.
pub const MODEL_DESTINATION_ENVIRONMENT_UNSUPPORTED: u16 = 3202;
/// The message template of `HBR-3202` from the registry.
pub const MODEL_DESTINATION_ENVIRONMENT_UNSUPPORTED_MESSAGE: &str =
    "destination environment is unsupported: {detail}";

/// `HBR-3203` message template.
pub const MODEL_UNKNOWN_ARCH: u16 = 3203;
/// The message template of `HBR-3203` from the registry.
pub const MODEL_UNKNOWN_ARCH_MESSAGE: &str = "unknown architecture: {detail}";

/// `HBR-3204` message template.
pub const MODEL_PRODUCT_TYPE_UNSUPPORTED: u16 = 3204;
/// The message template of `HBR-3204` from the registry.
pub const MODEL_PRODUCT_TYPE_UNSUPPORTED_MESSAGE: &str = "unsupported product type: {detail}";

/// `HBR-3205` message template.
pub const MODEL_CREDENTIAL_MODE_REFUSED: u16 = 3205;
/// The message template of `HBR-3205` from the registry.
pub const MODEL_CREDENTIAL_MODE_REFUSED_MESSAGE: &str =
    "credential file mode is permissive: {origin} carries mode {mode}";

/// `HBR-3206` message template.
pub const MODEL_CREDENTIAL_SOURCE_UNREADABLE: u16 = 3206;
/// The message template of `HBR-3206` from the registry.
pub const MODEL_CREDENTIAL_SOURCE_UNREADABLE_MESSAGE: &str =
    "credential source is unreadable: {origin}: {detail}";

/// `HBR-3207` message template.
pub const MODEL_SCALE_TARGET_UNKNOWN: u16 = 3207;
/// The message template of `HBR-3207` from the registry.
pub const MODEL_SCALE_TARGET_UNKNOWN_MESSAGE: &str = "requested target is unknown: {detail}";
