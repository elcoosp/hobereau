//! HM-45 runnable demo: the settings-to-flags catalog
//! (`examples/flags_table.rs` — uses fakes on Linux, zero tool
//! invocations).
//!
//! The demo walks the catalog's four behaviors over a scratch worktree:
//! 1. the flags table maps documented Xcode Debug/Release fixture values
//!    onto the REAL `swiftc`/`clang` syntheses (A1);
//! 2. a known-unmapped setting produces the not-supported notice naming
//!    it (A2, `HBR-0621`);
//! 3. `LLVM_LTO` under the peregrine backend yields the typed refusal
//!    citing the upstream gap (A3, `HBR-0622`);
//! 4. a sanitizer build plans a runtime-library embed action resolved
//!    through a fake toolchain's clang resource dir (A4).

use std::collections::BTreeMap;
use std::path::Path;

use hbr_compile::{
    ClangCompilePlan, FLAGS_TABLE, KNOWN_UNMAPPED, LinkBackend, Sanitizer, SwiftCompilePlan,
    clang_compile_argv, lto_decision, sanitizer_embed_action, sanitizer_runtime_path,
    settings_notices, swift_compile_argv,
};
use hbr_graph::Action;

/// The documented Xcode Debug-tuple defaults (the HM-39 oracle tuples'
/// documented values) as a map.
fn debug_map() -> BTreeMap<String, String> {
    [
        ("SWIFT_VERSION", "5"),
        ("SWIFT_OPTIMIZATION_LEVEL", "-Onone"),
        ("DEBUG_INFORMATION_FORMAT", "dwarf"),
        ("ENABLE_TESTABILITY", "YES"),
        ("GCC_OPTIMIZATION_LEVEL", "0"),
        ("GCC_GENERATE_DEBUGGING_SYMBOLS", "YES"),
    ]
    .into_iter()
    .map(|(k, v)| (k.to_owned(), v.to_owned()))
    .collect()
}

fn main() {
    // 1. A1 — the catalog maps the fixture values through the real
    //    syntheses. The Debug-tuple values are the documented Xcode
    //    defaults the HM-39 oracle tuples resolve to.
    let debug = debug_map();
    let swift_plan = SwiftCompilePlan {
        module_name: "HelloApp",
        module_dir: "build/HelloApp",
        triple: "arm64-apple-macos13.0",
        sources: &[],
        min_os: "13.0",
        settings: &debug,
        toolchain_fingerprint: "demo-toolchain",
        parse_as_library: false,
        num_threads: None,
        jobs: None,
        explicit_modules: false,
        bridging_header: None,
        macro_plugins: &[],
        toolchain_plugins: &[],
    };
    let clang_plan = ClangCompilePlan {
        language: "c",
        source: "src/main.c",
        output: "build/HelloApp/main.o",
        dep_file: "build/HelloApp/main.d",
        triple: &format!("arm64-apple-macos{}", "13.0"),
        arch: "arm64",
        min_os: "13.0",
        settings: &debug,
        pch: None,
        module_files: &[],
        framework_dirs: &[],
        overlay: None,
        swift_header: None,
        link_backend: LinkBackend::Ld64,
    };
    let swift_argv =
        swift_compile_argv(Path::new("/repo"), None, swift_plan).expect("catalog maps");
    let clang_argv =
        clang_compile_argv(Path::new("/repo"), None, clang_plan).expect("catalog maps");
    println!("table rows: {}", FLAGS_TABLE.len());
    println!("swift argv: {swift_argv:?}");
    println!("clang argv: {clang_argv:?}");

    // 2. A2 — the known-unmapped register is loud, never silent.
    let unmapped: BTreeMap<String, String> =
        [("GCC_DYNAMIC_NO_PIC", "YES"), ("PRODUCT_NAME", "HelloApp")]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
    for notice in settings_notices(&unmapped) {
        let diagnostic = notice.diagnostic();
        println!(
            "notice {} {} — {}",
            diagnostic.code(),
            diagnostic.message(),
            diagnostic.remediation()
        );
    }
    println!("known-unmapped register: {} settings", KNOWN_UNMAPPED.len());

    // 3. A3 — LTO under peregrine refuses with the upstream gap.
    let lto: BTreeMap<String, String> = [("LLVM_LTO", "YES_THIN")]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    match lto_decision(&lto, LinkBackend::Peregrine) {
        Ok(hbr_compile::LtoDecision::Refuse { detail, .. }) => println!(
            "lto refusal (HBR-0622): {detail} — peregrine rejects LTO today; \
             set link.backend = \"ld64\" to link with LTO"
        ),
        Ok(hbr_compile::LtoDecision::Proceed { .. }) => panic!("peregrine must refuse LTO"),
        Err(error) => panic!("the documented value must not fail closed: {error}"),
    }

    // 4. A4 — a sanitizer build plans the runtime embed action.
    let scratch = std::env::temp_dir().join(format!("hbr-compile-flags-{}", std::process::id()));
    let toolchain = scratch.join("Toolchains/XcodeDefault.xctoolchain");
    let darwin = toolchain.join("usr/lib/clang/17.0.1/lib/darwin");
    std::fs::create_dir_all(&darwin).expect("fake resource dir is creatable");
    std::fs::write(
        darwin.join("libclang_rt.asan_osx_dynamic.dylib"),
        b"asan-runtime-bytes",
    )
    .expect("fake runtime is writable");
    let runtime = sanitizer_runtime_path(&toolchain, Sanitizer::Address).expect("runtime resolves");
    let embed = sanitizer_embed_action(
        Path::new(&scratch),
        "HelloApp",
        Sanitizer::Address,
        &runtime,
    )
    .expect("embed action plans");
    println!(
        "embed action {} → {} (sanitizer: {:?}, key: {})",
        embed.id(),
        embed.output_path(),
        embed.sanitizer(),
        embed.key()
    );
    let _ = std::fs::remove_dir_all(&scratch);
}
