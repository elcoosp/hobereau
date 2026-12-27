//! The HM-101 A3 pin tests: the hello-world Swift CLI cross-compiles and
//! links on Linux through the REAL driver seam (the fake driver in T2 —
//! the scripted step's created Mach-O rides `ScriptStep::creates`; the
//! T4 tier is the same pipeline with the real swiftc, feature-gated and
//! ignored).

use std::path::PathBuf;

use hbr_exec::ToolResponse;
use hbr_fixtures::xip::{iphoneos_sdk_tree, write_sdk_xip};
use hbr_fixtures::{FakeDriver, ScriptStep, macho_object};
use hbr_sdk::compile::plan;
use hbr_sdk::error::SdkError;
use hbr_sdk::{
    AppleTarget, CrossCompileRequest, import_archive, run_cross_compile, sdk_version,
    write_hello_source,
};

/// Builds the full T2 fixture lane: an imported SDK under a temp cache
/// root, the hello-world source, and the work dir. Returns the cache dir
/// guard, the SDK root (the fingerprinted destination), the source path
/// and the work dir.
fn imported_sdk_lane() -> (tempfile::TempDir, PathBuf, PathBuf, PathBuf) {
    let cache = tempfile::tempdir().expect("the cache root creates");
    let source_dir = tempfile::tempdir().expect("the source dir creates");
    let work = tempfile::tempdir().expect("the work dir creates");
    let fixture = write_sdk_xip(source_dir.path(), &iphoneos_sdk_tree());
    let report = import_archive(&fixture, cache.path()).expect("the import succeeds");
    // The SDK ROOT is the tree's top-level entry (the fingerprinted
    // destination holds it); the plist and the tools live under it.
    let sdk_root = cache
        .path()
        .join(&report.destination)
        .join(report.top_level[0].clone());
    let source = write_hello_source(work.path()).expect("the hello source writes");
    (cache, sdk_root, source, work.path().to_path_buf())
}

/// HM-101 A3: "A hello-world Swift CLI for an Apple target
/// cross-compiles and links on Linux (T4 with a user-supplied SDK; fake
/// in T2)."
///
/// The T2 half: the deterministic plan gates on ADR-0031's matrix, then
/// the REAL driver seam executes the single `swiftc` invocation and the
/// output artifact lands with a content digest.
#[test]
fn hello_world_cross_compiles_over_the_fake_lane() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };

    // The compat gate reads the SDK's version from its SDKSettings.plist
    // (the fixture carries 26.4) and the swift version from the probe's
    // spelling — the go row plans the invocation.
    let swift_version = "Swift version 6.2.1 (swift-6.2.1-RELEASE)";
    let version = sdk_version(&sdk_root).expect("the fixture SDK carries a Version");
    assert_eq!(version, "26.4");
    let compile_plan = plan(&request, swift_version, &version).expect("the go row plans");
    assert_eq!(compile_plan.target.triple(), "arm64-apple-ios");
    let argv = compile_plan.argv.join(" ");
    assert!(
        argv.starts_with("swiftc -target arm64-apple-ios -sdk ")
            && argv.contains("-emit-executable -o "),
        "the plan is the deterministic swiftc invocation: {argv}"
    );

    // The fake driver executes the plan and creates the artifact — the
    // created bytes are a REAL Mach-O (the fixture builder's), so the
    // run's digest verification exercises a real object shape.
    let artifact = macho_object(b"hello world for an apple target").expect("the fixture builds");
    let output_relative = output
        .strip_prefix(&work)
        .expect("the output sits under the work dir")
        .to_path_buf();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(output_relative, artifact),
    ]);
    let report =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect("the fake lane compiles");
    assert_eq!(report.target.triple(), "arm64-apple-ios");
    assert_eq!(
        report.argv, compile_plan.argv,
        "the executed argv is the plan's"
    );
    assert!(report.output_bytes > 0, "the artifact carries bytes");
    assert_eq!(report.output_digest.len(), 64, "the artifact is digested");
    assert_eq!(
        report.output_digest,
        hbr_fs::Digest::of_file(&output)
            .expect("the artifact hashes")
            .to_hex(),
        "the report's digest is the artifact's content digest"
    );
    // The one-final-JSON rides the report.
    assert_eq!(report.to_json()["schema"], "sdk-cross-compile-v1");
}

/// The plan lowers to the exact deterministic `swiftc` argv: the source,
/// the imported SDK root, the output and the target triple, in the one
/// spelling the ADR-0031 matrix row names — byte-identical on every host.
#[test]
fn the_plan_lowers_to_the_exact_swiftc_argv() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    assert_eq!(
        compile_plan.argv,
        vec![
            "swiftc".to_owned(),
            "-target".to_owned(),
            "arm64-apple-ios".to_owned(),
            "-sdk".to_owned(),
            sdk_root.display().to_string(),
            "-emit-executable".to_owned(),
            "-o".to_owned(),
            output.display().to_string(),
            source.display().to_string(),
        ],
        "the plan is the exact argv the seam executes"
    );
    assert_eq!(
        compile_plan.sdk_root,
        sdk_root.display().to_string(),
        "the plan records the SDK root the environment carries"
    );
}

/// The user-supplied Darwin Swift resource root (an Xcode toolchain's
/// `usr/lib/swift`, or an SE-0387 Swift SDK's Swift resources) is threaded
/// into the plan as `-resource-dir`, and the linker is selected with
/// `-use-ld=lld`: the Linux swift.org toolchain ships neither the Darwin
/// platform support files (`iphoneos/layouts-arm64.yaml`, the
/// `libswiftCompatibility*` shims) nor a usable Darwin link step on its
/// own, so both ride the deterministic argv (HM-101 A3, T4).
#[test]
fn the_plan_threads_the_darwin_swift_resource_dir_and_lld() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let resource = tempfile::tempdir().expect("the resource root creates");
    std::fs::create_dir_all(resource.path().join("iphoneos")).expect("the platform dir creates");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: Some(resource.path()),
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    assert_eq!(
        compile_plan.argv,
        vec![
            "swiftc".to_owned(),
            "-target".to_owned(),
            "arm64-apple-ios".to_owned(),
            "-sdk".to_owned(),
            sdk_root.display().to_string(),
            "-resource-dir".to_owned(),
            resource.path().display().to_string(),
            "-use-ld=lld".to_owned(),
            "-emit-executable".to_owned(),
            "-o".to_owned(),
            output.display().to_string(),
            source.display().to_string(),
        ],
        "the resource root and the lld selection ride the deterministic argv"
    );
    let artifact = macho_object(b"hello world for an apple target").expect("the fixture builds");
    let output_relative = output
        .strip_prefix(&work)
        .expect("the output sits under the work dir")
        .to_path_buf();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(output_relative, artifact),
    ]);
    let report =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect("the fake lane compiles");
    assert_eq!(
        driver.invocations()[0].argv,
        compile_plan.argv,
        "the plan argv is the argv the seam executes"
    );
    assert!(report.output_bytes > 0, "the artifact carries bytes");
}

/// A `swift_resource_dir` that does not carry the target's platform
/// support directory is refused before any tool runs (`HBR-2609`): a
/// wrong host resource root would otherwise fail deep inside swiftc.
#[test]
fn an_unusable_darwin_swift_resource_dir_refuses_before_any_tool_runs() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let missing = work.join("no-such-swift-resource-dir");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: Some(&missing),
    };
    let error = plan(&request, "Swift version 6.2.1", "26.4").expect_err("the missing dir refuses");
    assert!(
        matches!(error, SdkError::ResourceDirInvalid { .. }),
        "the refusal is typed: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2609");

    let resource = tempfile::tempdir().expect("the resource root creates");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: Some(resource.path()),
    };
    let error = plan(&request, "Swift version 6.2.1", "26.4").expect_err("the empty dir refuses");
    assert!(
        matches!(error, SdkError::ResourceDirInvalid { .. }),
        "the refusal is typed: {error:?}"
    );
    assert!(
        error.diagnostic().message().contains("iphoneos"),
        "the refusal names the platform directory: {}",
        error.diagnostic().message()
    );
}

/// The run request carries the plan argv verbatim, the caller's work dir
/// and `SDKROOT` on the environment whitelist channel (A.6: never a key).
#[test]
fn the_run_request_carries_the_sdkroot_environment_and_work_dir() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let artifact = macho_object(b"hello world for an apple target").expect("the fixture builds");
    let output_relative = output
        .strip_prefix(&work)
        .expect("the output sits under the work dir")
        .to_path_buf();
    let driver = FakeDriver::new(vec![
        ScriptStep::new(&["swiftc"], ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(output_relative, artifact),
    ]);
    run_cross_compile(&compile_plan, &driver, &work, &output).expect("the fake lane compiles");
    let invocations = driver.invocations();
    assert_eq!(invocations.len(), 1, "exactly one swiftc call ran");
    let sent = &invocations[0];
    assert_eq!(sent.argv, compile_plan.argv, "the plan's argv is sent");
    assert_eq!(sent.cwd, work, "the call runs in the caller's work dir");
    assert_eq!(
        sent.env.get("SDKROOT").map(String::as_str),
        Some(compile_plan.sdk_root.as_str()),
        "SDKROOT rides the environment whitelist"
    );
    assert_eq!(
        sent.env.len(),
        1,
        "no other variable rides the scrubbed environment"
    );
}

/// The compatibility gate refuses BEFORE any tool invocation: an
/// unsupported pair (`HBR-2606`) plans nothing and runs nothing — the
/// driver's invocation log stays empty.
#[test]
fn an_unsupported_pair_refuses_before_any_tool_runs() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let driver = FakeDriver::new(Vec::new());

    // Swift below the 6.x floor.
    let error =
        plan(&request, "Swift version 5.10.1", "26.4").expect_err("the old toolchain refuses");
    assert!(
        matches!(error, SdkError::PairUnsupported { .. }),
        "the refusal is the matrix refusal: {error:?}"
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2606");
    assert!(
        driver.invocations().is_empty(),
        "no tool ran: the gate is ahead of the seam"
    );

    // SDK below the 26 floor.
    let error = plan(&request, "Swift version 6.2.1", "15.0").expect_err("the old SDK refuses");
    assert!(matches!(error, SdkError::PairUnsupported { .. }));

    // An unreadable version is undetermined — refused, never guessed.
    let error = plan(&request, "swift", "not-a-version").expect_err("the unreadable pair refuses");
    assert!(matches!(error, SdkError::PairUnsupported { .. }));
    assert!(
        driver.invocations().is_empty(),
        "still nothing ran: undecided refuses too"
    );
}

/// A failing tool (non-zero exit) refuses with `HBR-2608` and the tool's
/// own stderr in the detail — never a silent drop.
#[test]
fn a_failing_tool_refuses_with_the_tool_stderr() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swiftc"],
        ToolResponse::plain(1, Vec::new(), b"error: no such module\n".to_vec()),
    )]);
    let error =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect_err("the tool refuses");
    assert!(
        matches!(error, SdkError::CrossCompileFailed { .. }),
        "the failure is the compile refusal: {error:?}"
    );
    assert!(
        error
            .diagnostic()
            .message()
            .contains("error: no such module"),
        "the tool's stderr rides the detail: {}",
        error.diagnostic().message()
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2608");
}

/// The macOS target plans through the same gate (ADR-0031's macOS row).
#[test]
fn the_macos_target_plans_through_the_same_gate() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-macos");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::MacOS,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    assert_eq!(compile_plan.target.triple(), "arm64-apple-macos13.0");
    // The simulator family too.
    let output = work.join("hello-sim");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosSimulator,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    assert_eq!(compile_plan.target.triple(), "arm64-apple-ios-simulator");
}

/// The T4 real-tool tier (`#[cfg(feature = "sdk-t4")] #[ignore]` per
/// A.12): the SAME pipeline over the `RealDriver` seam with a Linux
/// swift.org toolchain and a user-supplied SDK import. Never a session
/// gate — CI with hardware runs
/// `cargo test -p hbr-sdk --features sdk-t4 -- --ignored`.
#[cfg(feature = "sdk-t4")]
#[ignore = "T4 real cross-compile: needs a Linux swift.org toolchain and an imported SDK; run with --ignored"]
#[test]
fn hello_world_cross_compiles_with_the_real_toolchain() {
    use std::collections::BTreeMap;

    use hbr_exec::RealDriver;
    use hbr_toolchain::probe_linux;

    // The lane requirements come from the environment: HBR_SDK_ROOT (an
    // imported SDK destination) and a PATH carrying swift. The SDK must
    // have been imported with `hobereau sdk import` by the operator.
    let sdk_root = std::path::PathBuf::from(
        std::env::var("HBR_SDK_ROOT").expect("HBR_SDK_ROOT names an imported SDK"),
    );
    // The Linux swift.org toolchain carries no Darwin Swift platform
    // support files: the operator supplies the resource root (an Xcode
    // toolchain's `usr/lib/swift` or an SE-0387 Swift SDK's Swift
    // resources) through `HBR_SWIFT_RESOURCE_DIR`.
    let resource_root = std::env::var("HBR_SWIFT_RESOURCE_DIR")
        .ok()
        .map(std::path::PathBuf::from);
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let work = tempfile::tempdir().expect("the work dir creates");
    let driver = RealDriver::new();
    let probe = probe_linux(&env, &driver, work.path()).expect("the probe succeeds");
    let swift = probe
        .hit("swift")
        .expect("a Linux swift.org toolchain must be on the PATH")
        .version
        .clone();
    let version = sdk_version(&sdk_root).expect("the imported SDK carries a Version");
    let source = write_hello_source(work.path()).expect("the source writes");
    let output = work.path().join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: resource_root.as_deref(),
    };
    let compile_plan = plan(&request, &swift, &version).expect("the matrix row decides");
    let report =
        run_cross_compile(&compile_plan, &driver, work.path(), &output).expect("the T4 compiles");
    assert!(report.output_bytes > 0, "a real artifact landed");
    let artifact = std::fs::read(&output).expect("the artifact reads");
    let magic = u32::from_le_bytes(
        artifact[..4]
            .try_into()
            .expect("the artifact has a Mach-O magic"),
    );
    assert_eq!(
        magic, 0xfeed_facf,
        "the compiled artifact is a 64-bit Mach-O executable"
    );
    let cputype = u32::from_le_bytes(
        artifact[4..8]
            .try_into()
            .expect("the artifact has a cputype"),
    );
    assert_eq!(cputype, 0x0100_000c, "the compiled artifact targets arm64");
    let filetype = u32::from_le_bytes(
        artifact[12..16]
            .try_into()
            .expect("the artifact has a filetype"),
    );
    assert_eq!(
        filetype, 2,
        "the compiled artifact is an executable (MH_EXECUTE)"
    );
}

/// The T4 macOS-host real proof: the same lane compiles, links and RUNS
/// a hello-world CLI for the macOS Apple target against the host's
/// `MacOSX` SDK (the ADR-0031 macOS row) — the "cross-compiles and links"
/// pin witnessed end to end on a real toolchain (this is the macOS host
/// tier, not the Linux-host tier the pin names). The produced executable
/// is executed and its stdout is the hello-world line.
#[cfg(all(feature = "sdk-t4", target_os = "macos"))]
#[ignore = "T4 real link-and-run: needs a macOS host and its MacOSX SDK; run with --ignored"]
#[test]
fn hello_world_macos_target_compiles_links_and_runs_with_the_real_toolchain() {
    use std::collections::BTreeMap;

    use hbr_exec::{RealDriver, ToolDriver as _, ToolRequest};
    use hbr_toolchain::probe_linux;

    let work = tempfile::tempdir().expect("the work dir creates");
    let driver = RealDriver::new();
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let sdk_path = driver
        .run(&ToolRequest::new(
            &["xcrun", "--sdk", "macosx", "--show-sdk-path"],
            work.path(),
            "t4-sdk-path",
        ))
        .expect("xcrun resolves the MacOSX SDK");
    assert_eq!(sdk_path.exit, 0, "xcrun --show-sdk-path succeeds");
    let sdk_root = PathBuf::from(String::from_utf8_lossy(&sdk_path.stdout).trim().to_owned());
    let probe = probe_linux(&env, &driver, work.path()).expect("the probe succeeds");
    let swift = probe
        .hit("swift")
        .expect("a host swift toolchain must be on the PATH")
        .version
        .clone();
    let version = sdk_version(&sdk_root).expect("the MacOSX SDK carries a Version");
    let source = write_hello_source(work.path()).expect("the source writes");
    let output = work.path().join("hello-macos");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::MacOS,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, &swift, &version).expect("the macOS row decides");
    let report =
        run_cross_compile(&compile_plan, &driver, work.path(), &output).expect("the T4 links");
    assert!(report.output_bytes > 0, "a real artifact landed");
    let artifact = std::fs::read(&output).expect("the artifact reads");
    let magic = u32::from_le_bytes(
        artifact[..4]
            .try_into()
            .expect("the artifact has a Mach-O magic"),
    );
    assert_eq!(
        magic, 0xfeed_facf,
        "the linked artifact is a 64-bit Mach-O executable"
    );
    let cputype = u32::from_le_bytes(
        artifact[4..8]
            .try_into()
            .expect("the artifact has a cputype"),
    );
    assert_eq!(cputype, 0x0100_000c, "the artifact targets arm64");
    let filetype = u32::from_le_bytes(
        artifact[12..16]
            .try_into()
            .expect("the artifact has a filetype"),
    );
    assert_eq!(filetype, 2, "the artifact is an executable (MH_EXECUTE)");
    let run = driver
        .run(&ToolRequest::new(
            &[output.to_str().expect("the output path is UTF-8")],
            work.path(),
            "t4-run",
        ))
        .expect("the linked executable runs on the host");
    assert_eq!(run.exit, 0, "the linked executable exits 0");
    assert_eq!(
        String::from_utf8_lossy(&run.stdout).trim(),
        "hello from hobereau on linux",
        "the linked executable prints the hello-world line"
    );
}

/// A driver the script cannot answer (the seam's own refusal) is a typed
/// `HBR-2608` compile failure carrying the seam's diagnostic — never a
/// silent pass.
#[test]
fn a_driver_refusal_refuses_the_compile() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let driver = FakeDriver::new(Vec::new());
    let error =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect_err("the seam refuses");
    assert!(
        matches!(error, SdkError::CrossCompileFailed { .. }),
        "the driver refusal is a compile failure: {error:?}"
    );
    assert!(
        error
            .diagnostic()
            .message()
            .contains("could not be spawned"),
        "the seam's diagnostic rides the detail: {}",
        error.diagnostic().message()
    );
    assert_eq!(error.diagnostic().code().to_string(), "HBR-2608");
}

/// A directory sitting at the output path is not an artifact: the lane
/// verifies the output is a regular file, never a directory left by a
/// misbehaving tool (`HBR-2608`).
#[test]
fn a_directory_at_the_output_path_refuses_as_no_artifact() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    std::fs::create_dir_all(&work).expect("the work dir creates");
    let output = work.join("hello-dir");
    std::fs::create_dir(&output).expect("the directory creates");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swiftc"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]);
    let error =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect_err("a directory refuses");
    assert!(
        matches!(error, SdkError::CrossCompileFailed { .. }),
        "the directory is a compile failure: {error:?}"
    );
    assert!(
        error.diagnostic().message().contains("no artifact landed"),
        "the refusal names the missing artifact: {}",
        error.diagnostic().message()
    );
}

/// Exit 0 with no artifact landed is refused: the lane verifies the
/// artifact's presence and digest, never trusts the exit code alone.
#[test]
fn a_zero_exit_without_an_artifact_refuses() {
    let (_cache, sdk_root, source, work) = imported_sdk_lane();
    let output = work.join("hello-ios");
    let request = CrossCompileRequest {
        source: &source,
        sdk_root: &sdk_root,
        target: AppleTarget::IosDevice,
        output: &output,
        swift_resource_dir: None,
    };
    let compile_plan = plan(&request, "Swift version 6.2.1", "26.4").expect("the go row plans");
    let driver = FakeDriver::new(vec![ScriptStep::new(
        &["swiftc"],
        ToolResponse::plain(0, Vec::new(), Vec::new()),
    )]);
    let error =
        run_cross_compile(&compile_plan, &driver, &work, &output).expect_err("no artifact refuses");
    assert!(
        matches!(error, SdkError::CrossCompileFailed { .. }),
        "the missing artifact is a compile failure: {error:?}"
    );
    assert!(
        error.diagnostic().message().contains("no artifact landed"),
        "the refusal names the missing artifact: {}",
        error.diagnostic().message()
    );
}
