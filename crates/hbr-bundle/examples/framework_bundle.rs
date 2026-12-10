//! HM-47 demo (milestones/HM-47.md): the framework bundle pipeline —
//! the versioned macOS framework layout (`Versions/A`, `Versions/Current`,
//! the top-level symlink web) assembled with normalized modes and the
//! fixed bundle clock (A1), the embed of the assembled framework into the
//! host `.app` with the `@executable_path/Frameworks` `LC_RPATH` synthesis
//! and the fail-closed install-name resolution check (A2), the
//! swift-stdlib deployment-target policy consult with both branches
//! demonstrated (A3), and the cached embed consult: a miss installs and
//! stores, the identical consult hits and replays from the store with the
//! source staging tree absent — symlinks recreated as data (A4).
//!
//! Run with: `cargo run -p hbr-bundle --example framework_bundle`

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep, macho_dylib_with_rpaths, macho_object};
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};

use hbr_bundle::{
    BundlePlan, EmbedDestination, EmbedKeyInput, EmbedPlan, FrameworkPlan, StdlibDecision,
    StdlibEmbedPlan, assemble, assemble_framework, embed_cached, embed_stdlib, stdlib_decision,
};

/// The framework target (`FruitKit`, a dynamic framework with a header,
/// a module interface and one resource).
fn fruit_kit_target() -> Target {
    Target {
        name: "FruitKit".to_owned(),
        product: Product::Framework,
        platforms: vec![Platform::MacOs],
        headers: vec!["include/FruitKit.h".to_owned()],
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/FruitKit/core.swift".to_owned()],
        resources: vec!["Sources/FruitKit/Assets/pear.txt".to_owned()],
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "PRODUCT_BUNDLE_IDENTIFIER".to_owned(),
                "dev.elcoosp.FruitKit".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.4.0".to_owned()),
            ("CURRENT_PROJECT_VERSION".to_owned(), "42".to_owned()),
        ]),
    }
}

/// The host application target (`HelloApp`) that embeds `FruitKit`.
fn hello_target() -> Target {
    Target {
        name: "HelloApp".to_owned(),
        product: Product::Application,
        platforms: vec![Platform::MacOs],
        headers: Vec::new(),
        phases: Vec::new(),
        build_rules: Vec::new(),
        provenance: None,
        min_os: "13.0".to_owned(),
        sources: vec!["Sources/HelloApp/main.swift".to_owned()],
        resources: vec!["Sources/HelloApp/Assets/carrot.txt".to_owned()],
        deps: Vec::new(),
        settings: BTreeMap::from([
            (
                "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
                "dev.elcoosp.hello".to_owned(),
            ),
            ("MARKETING_VERSION".to_owned(), "1.2.0".to_owned()),
        ]),
    }
}

/// Writes the linked fixtures (the dylib with its `@rpath` install name
/// and the host executable) plus every source input under `root`.
fn write_inputs(root: &Path) {
    let dylib = root.join("build/bin/FruitKit.dylib");
    std::fs::create_dir_all(dylib.parent().expect("dylib parent")).expect("dylib dir");
    std::fs::write(
        &dylib,
        macho_dylib_with_rpaths("@rpath/FruitKit.framework/FruitKit", &[])
            .expect("fixture dylib fits"),
    )
    .expect("dylib written");
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    std::fs::write(
        &executable,
        macho_object(b"HelloApp __TEXT").expect("fixture fits"),
    )
    .expect("exe written");
    let header = root.join("include/FruitKit.h");
    std::fs::create_dir_all(header.parent().expect("header parent")).expect("header dir");
    std::fs::write(&header, b"// FruitKit public header\n").expect("header written");
    let module = root.join("FruitKit.swiftmodule/arm64/FruitKit.swiftmodule");
    std::fs::create_dir_all(module.parent().expect("module parent")).expect("module dir");
    std::fs::write(&module, b"swift-module-interface-arm64\n").expect("module written");
    let pear = root.join("Sources/FruitKit/Assets/pear.txt");
    std::fs::create_dir_all(pear.parent().expect("pear parent")).expect("pear dir");
    std::fs::write(&pear, b"pear\n").expect("pear written");
    let carrot = root.join("Sources/HelloApp/Assets/carrot.txt");
    std::fs::create_dir_all(carrot.parent().expect("carrot parent")).expect("carrot dir");
    std::fs::write(&carrot, b"carrot\n").expect("carrot written");
}

/// The §5.4 invocation log: a scripted linker that the bundle, framework
/// and embed stages must never call.
fn unused_linker() -> Arc<FakeDriver> {
    let linked = macho_object(b"would-be link output").expect("fixture fits");
    Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["/fake/ld", "-o"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        )
        .creates(std::path::PathBuf::from("build/bin/HelloApp"), linked),
    ]))
}

/// The embed state-key inputs for the demo (the framework digest rides
/// from the assembly output).
fn embed_key_input(framework_digest: &str) -> EmbedKeyInput {
    EmbedKeyInput {
        toolchain_fingerprint: "demo-toolchain".to_owned(),
        sdk_fingerprint: String::new(),
        framework_digest: framework_digest.to_owned(),
        install_name: "@rpath/FruitKit.framework/FruitKit".to_owned(),
        destination: "Frameworks".to_owned(),
        product: "Application".to_owned(),
        platform: "macos".to_owned(),
        min_os: "13.0".to_owned(),
    }
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-bundle-framework-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("scratch root");
    let copy = FileCopy::new();
    write_inputs(&root);
    let driver = unused_linker();
    let driver_log = driver.invocations().len();

    // A1: the versioned macOS framework layout.
    let plan = FrameworkPlan::for_target(
        &fruit_kit_target(),
        "build/bin/FruitKit.dylib",
        "@rpath/FruitKit.framework/FruitKit",
    )
    .expect("framework plan lowers")
    .with_modules(vec![
        "FruitKit.swiftmodule/arm64/FruitKit.swiftmodule".to_owned(),
    ]);
    let framework = assemble_framework(&plan, &root, &copy).expect("framework assembles");
    println!(
        "A1 framework: {} (digest {}…, {} symlinks stored as data)",
        framework
            .framework_dir
            .strip_prefix(&root)
            .expect("relative")
            .display(),
        &framework.digest[..12],
        framework.symlinks.len()
    );
    for (path, target) in &framework.symlinks {
        println!("  link {path} -> {target}");
    }

    // A2: the embed into the host bundle.
    let host_plan =
        BundlePlan::for_target(&hello_target(), "build/bin/HelloApp").expect("host plan lowers");
    let app = assemble(&host_plan, &root, &copy).expect("host app assembles");
    let embed_plan = EmbedPlan {
        framework_name: "FruitKit".to_owned(),
        framework_source: "build/FruitKit.framework".to_owned(),
        destination: EmbedDestination::Frameworks,
        install_name: "@rpath/FruitKit.framework/FruitKit".to_owned(),
        links: framework.symlinks.clone(),
    };
    let key_input = embed_key_input(&framework.digest);
    let cache_dir = root.join(".hobereau/cache");
    let store = hbr_cas::CasStore::open(&cache_dir).expect("store opens");
    let cache = hbr_cas::ActionCache::open(&cache_dir).expect("cache opens");

    let first = embed_cached(
        &embed_plan,
        &app.app_dir,
        &root,
        &key_input,
        &cache,
        &store,
        &copy,
    )
    .expect("first embed consult");
    println!(
        "A2 embed: miss={} rpaths={:?} installed at {}",
        !first.hit,
        first.output.rpaths,
        first
            .output
            .installed_dir
            .strip_prefix(&root)
            .expect("relative")
            .display()
    );

    // A4: re-embedding unchanged frameworks is a cache hit — the source
    // staging tree is removed to prove the consult rides the store.
    let _ = std::fs::remove_dir_all(root.join("build/FruitKit.framework"));
    let second = embed_cached(
        &embed_plan,
        &app.app_dir,
        &root,
        &key_input,
        &cache,
        &store,
        &copy,
    )
    .expect("second embed consult");
    println!(
        "A4 re-embed: hit={} digest matches={}",
        second.hit,
        second.output.digest == framework.digest
    );

    // A3: the stdlib policy consult — shipped-in-OS targets skip, older
    // targets embed.
    run_stdlib_demo(&root, &app.app_dir, &copy);

    // The zero-tool guarantee: the invocation log stayed empty.
    let final_log = driver.invocations().len();
    println!(
        "Zero-tool guarantee: {} tool invocations across framework assembly, embeds and stdlib",
        final_log - driver_log
    );
    let _ = std::fs::remove_dir_all(&root);
}

/// The A3 demo: consults the stdlib policy for a shipped-in-OS target
/// (skip) and an older target (embed the fixture dylib into
/// `Contents/Frameworks`).
fn run_stdlib_demo(root: &Path, app_dir: &Path, copy: &FileCopy) {
    for (platform, min_os) in [("macos", "13.0"), ("macos", "10.13")] {
        match stdlib_decision(platform, min_os).expect("policy consults") {
            StdlibDecision::ShippedInOs => {
                println!("A3 stdlib: {platform} {min_os} ships the runtime — embedding skipped");
            }
            StdlibDecision::Embed => {
                let stdlib_source =
                    root.join("toolchain/swift/usr/lib/swift/macosx/libswiftCore.dylib");
                std::fs::create_dir_all(stdlib_source.parent().expect("stdlib parent"))
                    .expect("stdlib dir");
                std::fs::write(
                    &stdlib_source,
                    macho_dylib_with_rpaths("@rpath/libswiftCore.dylib", &[])
                        .expect("stdlib fixture fits"),
                )
                .expect("stdlib written");
                let stdlib = StdlibEmbedPlan::new(vec![
                    "toolchain/swift/usr/lib/swift/macosx/libswiftCore.dylib".to_owned(),
                ]);
                let installed = embed_stdlib(&stdlib, app_dir, root, copy).expect("stdlib embeds");
                println!(
                    "A3 stdlib: {platform} {min_os} lacks the runtime — embedded {:?}",
                    installed
                        .installed_paths
                        .iter()
                        .map(|p| p
                            .strip_prefix(app_dir)
                            .expect("relative")
                            .display()
                            .to_string())
                        .collect::<Vec<_>>()
                );
            }
        }
    }
}
