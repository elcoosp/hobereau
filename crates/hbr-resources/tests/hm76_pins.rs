//! HM-76 pin tests (milestones/HM-76.md): the metal delegation —
//! per-shader compiles to `.air` with `-MMD` depfiles, the metallib link,
//! the MTL_* settings mapping (golden), header-precise invalidation keyed
//! on the discovered headers, the `SwiftPM` `default.metallib` placement and
//! the typed Linux refusal — all on Linux over the
//! [`hbr_fixtures::FakeDriver`] (T1 for the pure logic, T2 for the seams;
//! zero real tool invocations; the T3 oracle comparison is the macOS CI
//! `corpus` lane, ADR-0025).
//!
//! Plan pins (milestones/HM-76.md, Acceptance pins):
//! - A1: "Metal compile and link actions use documented argv with MTL_*
//!   settings mapping (golden); header edits invalidate dependent shaders
//!   only."
//! - A2: "A missing Metal toolchain component is a doctor failure with
//!   the fix command and a build diagnostic, not a crash." (The doctor
//!   half is pinned in `crates/hbr-toolchain/tests/hm76_pins.rs`; this
//!   file pins the build-diagnostic half.)
//! - A3: "`SwiftPM` metal resources produce default.metallib in the
//!   resource bundle."
//! - A4: "Output .metallib is deterministic across roots (T3) or the
//!   nondeterminism source is documented."

#![deny(missing_docs)]

#[path = "common/mod.rs"]
mod common;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use common::{scratch, write_file};
use hbr_cas::{ActionCache, CasStore};
use hbr_diag::{Code, Diagnostic, codes};
use hbr_fixtures::golden_check_str;
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_resources::{
    CachedMetal, METAL_DEFAULT_LIB, MetalActionKind, MetalCompileOptions, MetalDebugInfo,
    ResourceCache, ResourceError, compile_metal_shaders, compile_metal_shaders_cached,
    metal_actions, metal_compile_argv, metal_link_argv, mtl_settings_flags,
};
use hbr_toolchain::{ToolDriver, ToolRequest, ToolResponse};

/// The deterministic fake compiled `.air` bytes the scripted metal writes.
const AIR_BYTES: &[u8] = b"AIR-FIXTURE-v1\n";

/// The deterministic fake linked metallib bytes the scripted link writes.
const LIB_BYTES: &[u8] = b"METALLIB-FIXTURE-v1\n";

/// The GCC depfile the scripted compile writes for `Main.metal` (the
/// clang-driver `-MMD` shape: the absolute `.air` target, continuation
/// lines, the shader and its header as dependencies).
fn main_depfile(root: &Path) -> String {
    format!(
        "{}: \\\n  {} \\\n  {}\n",
        root.join("build/resources/.metal/Resources/Shaders/Main.air")
            .display(),
        root.join("Resources/Shaders/Main.metal").display(),
        root.join("Resources/Shaders/Common.h").display(),
    )
}

/// The GCC depfile the scripted compile writes for `Kernel.metal` (its own
/// header — editing `Common.h` must not invalidate this shader).
fn kernel_depfile(root: &Path) -> String {
    format!(
        "{}: \\\n  {} \\\n  {}\n",
        root.join("build/resources/.metal/Resources/Shaders/Kernel.air")
            .display(),
        root.join("Resources/Shaders/Kernel.metal").display(),
        root.join("Resources/Shaders/Kernel.h").display(),
    )
}

/// The compile options with a stable fake fingerprint and the full MTL_*
/// mapping the golden pins.
fn options() -> MetalCompileOptions {
    MetalCompileOptions::new("fake-metal-fingerprint-1")
        .expect("the options validate")
        .with_language_version("metal3.1")
        .with_fast_math()
        .with_debug_info(MetalDebugInfo::LineTablesOnly)
        .with_define("DEBUG", "")
        .with_define("SHADER_VERSION", "2")
        .with_header_search_path("Resources/Shaders")
        .with_header_search_path("generated/include")
        .with_core_image()
        .with_timeout(Duration::from_secs(60))
}

/// The §6 raw env the request scrubs.
fn raw_env() -> BTreeMap<String, String> {
    BTreeMap::from([("PATH".to_owned(), "/usr/bin:/bin".to_owned())])
}

/// The fixture shader tree: two shaders, each with its own header.
fn fixture_shader_tree(root: &Path) {
    write_file(
        &root.join("Resources/Shaders/Main.metal"),
        b"#include \"Common.h\"\nfragment float4 main_shader() { return float4(1.0); }\n",
    );
    write_file(
        &root.join("Resources/Shaders/Kernel.metal"),
        b"#include \"Kernel.h\"\nkernel void kernel_shader() {}\n",
    );
    write_file(
        &root.join("Resources/Shaders/Common.h"),
        b"float4 tint();\n",
    );
    write_file(&root.join("Resources/Shaders/Kernel.h"), b"void tint();\n");
}

/// The planned actions for the fixture tree (the fake's script comes from
/// this, so the recorded argv IS the planned argv).
fn planned(root: &Path) -> Vec<hbr_resources::MetalAction> {
    let inputs = vec![
        "Resources/Shaders/Main.metal".to_owned(),
        "Resources/Shaders/Kernel.metal".to_owned(),
    ];
    metal_actions(root, &inputs, &root.join("build/resources"), &options())
        .expect("the plan builds")
}

/// The scripted metal steps for one consult over the fixture tree: per
/// planned action, a step matching that action's full argv and creating
/// its documented outputs. Compiles write their `.air` intermediate and
/// the `.d` depfile; the link writes the library at the bundle root.
fn metal_steps(root: &Path, actions: &[hbr_resources::MetalAction]) -> Vec<ScriptStep> {
    let mut steps = Vec::new();
    for action in actions {
        let pattern: Vec<&str> = action.argv.iter().map(String::as_str).collect();
        let mut step = ScriptStep::new(&pattern, ToolResponse::plain(0, Vec::new(), Vec::new()))
            .creates(
                root.join("build/resources").join(&action.output),
                match action.kind {
                    MetalActionKind::Compile => AIR_BYTES,
                    MetalActionKind::Link => LIB_BYTES,
                },
            );
        if action.kind == MetalActionKind::Compile {
            let depfile_bytes = match action.inputs.first().expect("one input").as_str() {
                "Resources/Shaders/Main.metal" => main_depfile(root),
                _ => kernel_depfile(root),
            };
            step = step.creates(
                root.join("build/resources").join(&action.depfile),
                depfile_bytes.into_bytes(),
            );
        }
        steps.push(step);
    }
    steps
}

/// A driver standing in for a host without the Metal toolchain component:
/// the seam refuses with the `HBR-1006` spawn failure, exactly what the
/// real driver emits when the `metal` binary is absent (Xcode 26 ships
/// the Metal toolchain as a separately downloadable component).
struct UnavailableDriver;

impl ToolDriver for UnavailableDriver {
    fn run(&self, _req: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        Err(Diagnostic::new(
            Code::new(codes::EXEC_SPAWN),
            "metal could not be spawned: No such file or directory (os error 2)",
            "probe the toolchain so metal resolves before the compile consult",
        ))
    }
}

/// HM-76 A1 (golden half): "Metal compile and link actions use documented
/// argv with MTL_* settings mapping (golden)". The pure argv builders'
/// output is pinned byte-for-byte for the three documented steps — the
/// full-mapping compile, the minimal-mapping compile and the link.
#[test]
fn hm76_a1_metal_argv_golden() {
    let mut rendered = String::new();
    let compile = metal_compile_argv(
        "Resources/Shaders/Main.metal",
        "build/resources/.metal/Resources/Shaders/Main.air",
        "build/resources/.metal/Resources/Shaders/Main.d",
        &options(),
    );
    let _ = writeln!(rendered, "compile shader (full MTL mapping):");
    for (index, segment) in compile.iter().enumerate() {
        let _ = writeln!(rendered, "  {index:>2} {segment}");
    }
    let minimal =
        MetalCompileOptions::new("fake-metal-fingerprint-1").expect("the options validate");
    let compile_minimal = metal_compile_argv(
        "Resources/Shaders/Kernel.metal",
        "build/resources/.metal/Resources/Shaders/Kernel.air",
        "build/resources/.metal/Resources/Shaders/Kernel.d",
        &minimal,
    );
    let _ = writeln!(rendered, "compile shader (default mapping):");
    for (index, segment) in compile_minimal.iter().enumerate() {
        let _ = writeln!(rendered, "  {index:>2} {segment}");
    }
    let link = metal_link_argv(
        &[
            ".metal/Resources/Shaders/Main.air".to_owned(),
            ".metal/Resources/Shaders/Kernel.air".to_owned(),
        ],
        "build/resources/default.metallib",
        &options(),
    );
    let _ = writeln!(rendered, "link shaders:");
    for (index, segment) in link.iter().enumerate() {
        let _ = writeln!(rendered, "  {index:>2} {segment}");
    }
    golden_check_str(Path::new("tests/goldens/hm76_metal_argv_v1.txt"), &rendered)
        .expect("the documented argv shapes are pinned by the golden");
}

/// HM-76 A1 (T1 half): the MTL_* settings mapping is a pure function with
/// the documented fixed order; the debug-info mapping is fail closed.
#[test]
fn hm76_a1_mtl_settings_mapping_is_pure_and_fail_closed() {
    let flags = mtl_settings_flags(&options(), false);
    assert_eq!(
        flags,
        [
            "-std=metal3.1",
            "-gline-tables-only",
            "-ffast-math",
            "-DDEBUG",
            "-DSHADER_VERSION=2",
            "-IResources/Shaders",
            "-Igenerated/include",
            "-fcikernel",
        ],
        "the compile flags in the documented fixed order"
    );
    let link_flags = mtl_settings_flags(&options(), true);
    assert_eq!(
        link_flags,
        [
            "-std=metal3.1",
            "-gline-tables-only",
            "-ffast-math",
            "-cikernel"
        ],
        "the link carries no definitions or includes (it consumes .air)"
    );
    assert!(matches!(
        MetalDebugInfo::from_setting("NO"),
        Ok(MetalDebugInfo::None)
    ));
    assert!(matches!(
        MetalDebugInfo::from_setting("YES"),
        Ok(MetalDebugInfo::LineTablesOnly)
    ));
    assert!(matches!(
        MetalDebugInfo::from_setting("WITH_SOURCE"),
        Ok(MetalDebugInfo::Source)
    ));
    assert!(matches!(
        MetalDebugInfo::from_setting("INCLUDE_SOURCE"),
        Ok(MetalDebugInfo::Source)
    ));
    let error = MetalDebugInfo::from_setting("SOMETIMES")
        .expect_err("an unknown debug-info setting fails closed");
    assert_eq!(error.diagnostic().code().raw(), 1326);
    let hbr_resources::ResourceError::MetalPlanInvalid { input, .. } = &error else {
        panic!("expected MetalPlanInvalid, got {error:?}");
    };
    assert!(input.contains("MTL_ENABLE_DEBUG_INFO"), "{input}");
}

/// HM-76 A1 (e2e half): the planned actions run through the `ToolDriver`
/// seam exactly as planned, one invocation per action, the `.air`
/// intermediates and depfiles land under the `.metal` root and the linked
/// library at the bundle root; the depfiles' discovered headers ride the
/// output (the invalidation evidence).
#[test]
fn hm76_a1_actions_run_and_outputs_land() {
    let root = scratch("hm76-a1");
    fixture_shader_tree(&root);
    let actions = planned(&root);
    assert_eq!(actions.len(), 3, "2 compiles + 1 link");
    let driver = FakeDriver::new(metal_steps(&root, &actions));
    let output = compile_metal_shaders(
        &driver,
        &root,
        &[
            "Resources/Shaders/Main.metal".to_owned(),
            "Resources/Shaders/Kernel.metal".to_owned(),
        ],
        &root.join("build/resources"),
        &options(),
        &raw_env(),
    )
    .expect("the fake metal compiles and links");
    assert_eq!(
        driver.invocations().len(),
        actions.len(),
        "one run per action"
    );
    for (recorded, action) in driver.invocations().iter().zip(&actions) {
        assert_eq!(
            &recorded.argv, &action.argv,
            "the recorded argv IS the plan"
        );
        assert_eq!(recorded.argv[0], "metal", "the tool, never a path");
    }
    // The observable output is the linked library; the `.air`/`.d`
    // intermediates stay out of the list.
    assert_eq!(output.files, vec![METAL_DEFAULT_LIB.to_owned()]);
    assert!(
        root.join("build/resources/.metal/Resources/Shaders/Main.air")
            .is_file(),
        "the compile intermediate exists"
    );
    assert!(
        root.join("build/resources/.metal/Resources/Shaders/Main.d")
            .is_file(),
        "the -MMD depfile exists"
    );
    // The discovered headers (A1's evidence): Main includes Common.h,
    // Kernel includes Kernel.h.
    assert_eq!(
        output
            .headers
            .get("Resources/Shaders/Main.metal")
            .expect("Main's depfile is parsed"),
        &["Resources/Shaders/Common.h".to_owned()],
    );
    assert_eq!(
        output
            .headers
            .get("Resources/Shaders/Kernel.metal")
            .expect("Kernel's depfile is parsed"),
        &["Resources/Shaders/Kernel.h".to_owned()],
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-76 A1 (invalidation half): "header edits invalidate dependent
/// shaders only."
///
/// The per-family cached consult: after the warm-up consults, editing
/// `Common.h` re-runs ONLY `Main.metal`'s compile — `Kernel.metal` (whose
/// depfile names `Kernel.h`) and the link hit the cache without any
/// invocation.
#[test]
fn hm76_a1_header_edits_invalidate_dependent_shaders_only() {
    let root = scratch("hm76-a1b");
    fixture_shader_tree(&root);
    let cache_dir = root.join(".hbr/cache");
    let handles = ResourceCache {
        store: &CasStore::open(&cache_dir).expect("store opens"),
        cache: &ActionCache::open(&cache_dir).expect("cache opens"),
    };
    let actions = planned(&root);
    let driver = FakeDriver::new(metal_steps(&root, &actions));
    let inputs = vec![
        "Resources/Shaders/Main.metal".to_owned(),
        "Resources/Shaders/Kernel.metal".to_owned(),
    ];
    let out = root.join("build/resources");

    let consult = |driver: &FakeDriver| -> CachedMetal {
        compile_metal_shaders_cached(
            driver,
            &root,
            &inputs,
            &out,
            &options(),
            &raw_env(),
            &handles,
        )
        .expect("the consult runs")
    };

    // Consult 1: every family misses (the fresh output keys on the shader
    // digests alone), so all three actions run.
    let first = consult(&driver);
    assert!(!first.hit);
    assert_eq!(driver.invocations().len(), actions.len());

    // Consult 2: the compiles now key on their discovered headers, so they
    // re-run once (the warm-up miss); the link keys on the compiled `.air`
    // digests, which the fresh compiles reproduce byte-for-byte — it hits.
    let second = consult(&driver);
    assert!(!second.hit);
    assert_eq!(driver.invocations().len(), actions.len() + 2);

    // Consult 3: the keys are stable — a full hit, zero invocations.
    let third = consult(&driver);
    assert!(third.hit, "the warmed-up consult is a full hit");
    assert_eq!(driver.invocations().len(), actions.len() + 2);
    assert_eq!(
        second.keys, third.keys,
        "the keys are stable across consults"
    );

    // Edit exactly one header: Common.h (only Main.metal includes it).
    let common = root.join("Resources/Shaders/Common.h");
    let mut edited = std::fs::read(&common).expect("the header reads");
    edited.push(b'\n');
    std::fs::write(&common, &edited).expect("the header is edited");

    let fourth = consult(&driver);
    assert!(!fourth.hit, "an edited header recompiles its dependents");
    // Exactly one invocation: Main's compile. Kernel and the link hit.
    assert_eq!(driver.invocations().len(), actions.len() + 3);
    let last = &driver.invocations()[actions.len() + 2];
    assert_eq!(
        last.argv.last().expect("argv carries the path"),
        &root
            .join("Resources/Shaders/Main.metal")
            .display()
            .to_string(),
        "only the dependent shader's compile re-ran"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-76 A2 (build half): "A missing Metal toolchain component is a
/// doctor failure with the fix command and a build diagnostic, not a
/// crash." The build diagnostic half: a host without the `metal` tool
/// gets `HBR-1327`, naming macOS, remote execution and the component
/// install — never a silent skip. (The doctor half is pinned by
/// `crates/hbr-toolchain/tests/hm76_pins.rs`.)
#[test]
fn hm76_a2_missing_metal_toolchain_refuses_typed() {
    let root = scratch("hm76-a2");
    fixture_shader_tree(&root);
    let driver = UnavailableDriver;
    let error = compile_metal_shaders(
        &driver,
        &root,
        &["Resources/Shaders/Main.metal".to_owned()],
        &root.join("build/resources"),
        &options(),
        &raw_env(),
    )
    .expect_err("a host without the Metal toolchain refuses");
    let ResourceError::MetalToolUnavailable { tool, detail } = &error else {
        panic!("expected MetalToolUnavailable, got {error:?}");
    };
    assert_eq!(tool, "metal");
    assert!(detail.contains("could not be spawned"), "{detail}");
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().raw(), 1327);
    let combined = format!("{} | {}", diagnostic.message(), diagnostic.remediation());
    assert!(combined.contains("macOS"), "names macOS: {combined}");
    assert!(
        combined.contains("remote execution"),
        "names remote execution: {combined}"
    );
    assert!(
        combined.contains("downloadComponent metalToolchain"),
        "carries the component fix command: {combined}"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-76 A3: "`SwiftPM` metal resources produce default.metallib in the
/// resource bundle."
///
/// Planning with the `SwiftPM` resource-bundle library name emits exactly
/// one link per target whose output token is `default.metallib` at the
/// bundle root, consuming every compiled shader.
#[test]
fn hm76_a3_swiftpm_resources_produce_default_metallib() {
    let root = scratch("hm76-a3");
    fixture_shader_tree(&root);
    let inputs = vec![
        "Resources/Shaders/Main.metal".to_owned(),
        "Resources/Shaders/Kernel.metal".to_owned(),
    ];
    let actions = metal_actions(
        &root,
        &inputs,
        &root.join("build/HelloApp_HelloApp.bundle"),
        &MetalCompileOptions::new("fake-metal-fingerprint-1").expect("the options validate"),
    )
    .expect("the plan builds");
    let link = actions
        .iter()
        .find(|action| action.kind == MetalActionKind::Link)
        .expect("the target plans one link");
    assert_eq!(link.output, METAL_DEFAULT_LIB);
    assert_eq!(
        link.compiled.len(),
        inputs.len(),
        "the link consumes every compiled shader"
    );
    assert_eq!(
        link.inputs.len(),
        inputs.len(),
        "the link belongs to the whole target"
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// HM-76 A4: "Output .metallib is deterministic across roots (T3) or the
/// nondeterminism source is documented."
///
/// The T2 half: the consult keys are root-invariant (R0) — two checkout
/// roots with identical inputs produce identical compile and link keys,
/// and the replayed outputs are byte-identical. The T3 half (real metal
/// across roots) is the ignored test below.
#[test]
fn hm76_a4_consult_keys_are_root_invariant() {
    let root_a = scratch("hm76-a4-a");
    let root_b = scratch("hm76-a4-b");
    fixture_shader_tree(&root_a);
    fixture_shader_tree(&root_b);
    let inputs = vec![
        "Resources/Shaders/Main.metal".to_owned(),
        "Resources/Shaders/Kernel.metal".to_owned(),
    ];
    let mut keys_per_root: Vec<Vec<hbr_cas::ActionKey>> = Vec::new();
    for (label, root) in [("a", &root_a), ("b", &root_b)] {
        let cache_dir = root.join(".hbr/cache");
        let handles = ResourceCache {
            store: &CasStore::open(&cache_dir).expect("store opens"),
            cache: &ActionCache::open(&cache_dir).expect("cache opens"),
        };
        let driver = FakeDriver::new(metal_steps(root, &planned(root)));
        let cached = compile_metal_shaders_cached(
            &driver,
            root,
            &inputs,
            &root.join("build/resources"),
            &options(),
            &raw_env(),
            &handles,
        )
        .expect("the consult runs");
        // One warm-up miss later the keys stabilize; run to a full hit so
        // the compared keys are the header-seeded ones.
        let driver = FakeDriver::new(metal_steps(root, &planned(root)));
        let warmed = compile_metal_shaders_cached(
            &driver,
            root,
            &inputs,
            &root.join("build/resources"),
            &options(),
            &raw_env(),
            &handles,
        )
        .expect("the warm-up consult runs");
        let _ = label;
        let _ = cached;
        let driver = FakeDriver::new(metal_steps(root, &planned(root)));
        let stable = compile_metal_shaders_cached(
            &driver,
            root,
            &inputs,
            &root.join("build/resources"),
            &options(),
            &raw_env(),
            &handles,
        )
        .expect("the stable consult runs");
        assert!(stable.hit, "the third consult is a full hit");
        keys_per_root.push(warmed.keys.clone());
        keys_per_root.push(stable.keys);
    }
    assert_eq!(
        keys_per_root[0], keys_per_root[2],
        "the warmed keys are root-invariant (R0)"
    );
    assert_eq!(
        keys_per_root[1], keys_per_root[3],
        "the stable keys are root-invariant (R0)"
    );
    let _ = std::fs::remove_dir_all(&root_a);
    let _ = std::fs::remove_dir_all(&root_b);
}

/// HM-76 A4 (T3 half): the real metal tool links the same fixtures under
/// two checkout roots into byte-identical `.metallib` outputs. Skips when
/// no host metal resolves — the macOS CI `corpus` lane runs it against
/// the recorded toolchain (ADR-0025).
#[test]
#[cfg(feature = "corpus")]
#[ignore = "T3 real toolchain: needs a host metal; run with --ignored on macOS"]
fn a4_real_metal_output_is_deterministic_across_roots() {
    // The availability probe rides the spawn seam (HM-07 A1): one
    // `metal --version` request through the real driver.
    let probe_root = scratch("hm76-a4-t3-probe");
    let driver = hbr_exec::RealDriver::new();
    let probe = driver.run(&hbr_toolchain::ToolRequest::new(
        &["metal", "--version"],
        &probe_root,
        "hm76-a4-probe",
    ));
    if !probe.is_ok_and(|response| response.exit == 0) {
        eprintln!(
            "SKIP: no host metal toolchain — the macOS CI job records the real \
             .metallib determinism comparison (tool version stamped per C.7)"
        );
        let _ = std::fs::remove_dir_all(&probe_root);
        return;
    }
    let _ = std::fs::remove_dir_all(&probe_root);
    let mut digests: Vec<String> = Vec::new();
    for index in 0..2 {
        let root = scratch(&format!("hm76-a4-t3-{index}"));
        fixture_shader_tree(&root);
        let inputs = vec![
            "Resources/Shaders/Main.metal".to_owned(),
            "Resources/Shaders/Kernel.metal".to_owned(),
        ];
        let output = compile_metal_shaders(
            &driver,
            &root,
            &inputs,
            &root.join("build/resources"),
            &options(),
            &raw_env(),
        )
        .expect("the real metal compiles and links");
        let lib = std::fs::read(
            output
                .files
                .iter()
                .find(|file| file.as_str() == METAL_DEFAULT_LIB)
                .map(|file| root.join("build/resources").join(file))
                .expect("the library is the output"),
        )
        .expect("the linked library reads");
        digests.push(blake3::hash(&lib).to_hex().to_string());
        let _ = std::fs::remove_dir_all(&root);
    }
    assert_eq!(
        digests[0], digests[1],
        "the linked .metallib is byte-identical across roots"
    );
}

/// A planning refusal: an input outside the `.metal` set refuses typed
/// (`HBR-1326`) before any invocation, a missing input refuses too, and
/// an empty library token refuses.
#[test]
fn hm76_plan_refuses_unplannable_inputs() {
    let root = scratch("hm76-plan");
    fixture_shader_tree(&root);
    let error = metal_actions(
        &root,
        &["Resources/Shaders/Main.c".to_owned()],
        &root.join("build/resources"),
        &options(),
    )
    .expect_err("a .c input is not plannable");
    let ResourceError::MetalPlanInvalid { input, detail } = &error else {
        panic!("expected MetalPlanInvalid, got {error:?}");
    };
    assert_eq!(input, "Resources/Shaders/Main.c");
    assert!(detail.contains(".metal"), "{detail}");
    assert_eq!(error.diagnostic().code().raw(), 1326);

    let error = metal_actions(
        &root,
        &["Resources/Shaders/Missing.metal".to_owned()],
        &root.join("build/resources"),
        &options(),
    )
    .expect_err("a missing input is not plannable");
    let ResourceError::MetalPlanInvalid { input, .. } = &error else {
        panic!("expected MetalPlanInvalid, got {error:?}");
    };
    assert_eq!(input, "Resources/Shaders/Missing.metal");

    let options = options().with_lib_output("");
    let error = metal_actions(
        &root,
        &["Resources/Shaders/Main.metal".to_owned()],
        &root.join("build/resources"),
        &options,
    )
    .expect_err("an empty library token is not plannable");
    assert_eq!(error.diagnostic().code().raw(), 1326);
    let _ = std::fs::remove_dir_all(&root);
}

/// A malformed options field refuses typed (`HBR-1326`): an empty
/// fingerprint and an empty header search path, builder-set (the
/// re-validate-before-consult rule).
#[test]
fn hm76_options_refuse_malformed_fields() {
    let error = MetalCompileOptions::new("").expect_err("an empty fingerprint refuses");
    assert_eq!(error.diagnostic().code().raw(), 1326);
    let options = MetalCompileOptions::new("fake-metal-fingerprint-1")
        .expect("the options validate")
        .with_header_search_path("");
    let error = options
        .validate()
        .expect_err("an empty include path refuses");
    assert_eq!(error.diagnostic().code().raw(), 1326);
}
