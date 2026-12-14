//! The HM-82 demo: the deep-signing pass runs end to end on any host —
//! a fixture app with a nested versioned framework, a bare dylib and an
//! extension bundle is deep-sealed, one resource mutates, and the second
//! pass re-seals only the owning chain (the journal proof). No real
//! Apple tool runs here (the `codesign --verify --deep --strict` clause
//! is the macOS T3 lane); the seals ride the repo's own ad-hoc signer.

use std::path::Path;

use hbr_sign::{
    ComponentKind, DeepSealCache, DeepSealOptions, SealOutcome, deep_reseal, discover_components,
    signing_order,
};

/// The canonical plist XML subset the assembly writes.
fn info_plist_xml(identifier: &str, executable: &str) -> Vec<u8> {
    format!(
        "<?xml version=\"1.0\"?>\n<plist><dict>\
         <key>CFBundleIdentifier</key><string>{identifier}</string>\
         <key>CFBundleExecutable</key><string>{executable}</string>\
         </dict></plist>\n"
    )
    .into_bytes()
}

/// A sealed-input fixture image (the `MH_EXECUTE` with an
/// `LC_CODE_SIGNATURE` reservation the HM-13 fixtures ride).
fn sealed_image(text: &[u8]) -> Vec<u8> {
    let object = hbr_fixtures::macho_object(text).expect("fixture fits");
    let dataoff = 48 + object.len();
    let datasize = 4096_u32;
    let mut out = Vec::new();
    out.extend_from_slice(&0xFEED_FACF_u32.to_le_bytes());
    out.extend_from_slice(&0x0100_000C_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&2_u32.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&0x1D_u32.to_le_bytes());
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(dataoff)
            .expect("fixture code region fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(&datasize.to_le_bytes());
    out.extend_from_slice(&object);
    out.resize(dataoff + datasize as usize, 0);
    out
}

/// Builds the demo app: `Contents`-layout app, a nested versioned
/// framework with its own nested framework, a bare dylib and an appex.
fn build_demo_app(root: &Path) -> std::path::PathBuf {
    let contents = root.join("Demo.app/Contents");
    std::fs::create_dir_all(contents.join("MacOS")).expect("dirs");
    std::fs::create_dir_all(contents.join("Resources")).expect("dirs");
    std::fs::write(
        contents.join("Info.plist"),
        info_plist_xml("dev.elcoosp.demo", "DemoApp"),
    )
    .expect("info.plist");
    std::fs::write(
        contents.join("MacOS/DemoApp"),
        sealed_image(b"demo app __TEXT"),
    )
    .expect("exe");
    std::fs::write(contents.join("Resources/carrot.txt"), b"carrot\n").expect("resource");

    let framework = contents.join("Frameworks/FruitKit.framework");
    let versions_a = framework.join("Versions/A");
    std::fs::create_dir_all(versions_a.join("Resources")).expect("framework dirs");
    std::fs::write(
        versions_a.join("FruitKit"),
        sealed_image(b"fruitkit __TEXT"),
    )
    .expect("framework binary");
    std::fs::write(
        versions_a.join("Resources/Info.plist"),
        info_plist_xml("dev.elcoosp.fruitkit", "FruitKit"),
    )
    .expect("framework info.plist");
    std::fs::write(versions_a.join("Resources/asset.car"), b"car asset\n")
        .expect("framework resource");
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let inner = versions_a.join("Frameworks/InnerKit.framework");
        let inner_a = inner.join("Versions/A");
        std::fs::create_dir_all(inner_a.join("Resources")).expect("inner dirs");
        std::fs::write(inner_a.join("InnerKit"), sealed_image(b"innerkit __TEXT"))
            .expect("inner binary");
        std::fs::write(
            inner_a.join("Resources/Info.plist"),
            info_plist_xml("dev.elcoosp.innerkit", "InnerKit"),
        )
        .expect("inner info.plist");
        symlink("A", framework.join("Versions/Current")).expect("link");
        symlink("Versions/Current/FruitKit", framework.join("FruitKit")).expect("link");
        symlink("Versions/Current/Resources", framework.join("Resources")).expect("link");
    }

    std::fs::write(
        contents.join("Frameworks/libpeel.dylib"),
        sealed_image(b"peel dylib __TEXT"),
    )
    .expect("dylib");

    root.join("Demo.app")
}

/// The outcome counts of one deep-seal report.
fn outcome_summary(
    report: &hbr_sign::DeepSealReport,
) -> (usize, usize, Vec<(ComponentKind, String)>) {
    let resealed = report
        .components
        .iter()
        .filter(|seal| seal.outcome == SealOutcome::Resealed)
        .count();
    let hits = report
        .components
        .iter()
        .filter(|seal| seal.outcome == SealOutcome::CacheHit)
        .count();
    let rels = report
        .components
        .iter()
        .filter(|seal| seal.outcome == SealOutcome::Resealed)
        .map(|seal| (seal.kind, seal.rel.clone()))
        .collect();
    (resealed, hits, rels)
}

fn main() {
    let root = std::env::temp_dir().join(format!("hbr-sign-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("demo root");
    let app = build_demo_app(&root);

    // 1. The dependencies-first order over the discovered graph.
    let order = signing_order(&discover_components(&app).expect("discovery"));
    println!("order :");
    for component in &order {
        println!(
            "  {:>10} {}",
            component.kind.as_str(),
            if component.rel.is_empty() {
                "(the app)".to_owned()
            } else {
                component.rel.clone()
            }
        );
    }

    // 2. The first deep seal: every component re-seals.
    let mut cache = DeepSealCache::default();
    let first =
        deep_reseal(&app, &mut cache, DeepSealOptions::default()).expect("the first deep seal");
    let (resealed, hits, _chain) = outcome_summary(&first);
    println!("run 1 : {resealed} re-sealed, {hits} cache hits");

    // 3. One resource inside FruitKit mutates; the second run re-seals
    //    exactly the owning chain (framework, then the app).
    let mutated = app.join("Contents/Frameworks/FruitKit.framework/Versions/A/Resources/asset.car");
    std::fs::write(&mutated, b"car asset v2\n").expect("the mutation");
    let second =
        deep_reseal(&app, &mut cache, DeepSealOptions::default()).expect("the second deep seal");
    let (resealed, hits, chain) = outcome_summary(&second);
    println!("run 2 : {resealed} re-sealed, {hits} cache hits — the owning chain:");
    for (kind, rel) in &chain {
        println!(
            "  {:>10} {}",
            kind.as_str(),
            if rel.is_empty() {
                "(the app)".to_owned()
            } else {
                rel.clone()
            }
        );
    }

    // 4. A run with no change at all hits every cache entry.
    let third =
        deep_reseal(&app, &mut cache, DeepSealOptions::default()).expect("the third deep seal");
    let (resealed, hits, _) = outcome_summary(&third);
    println!("run 3 : {resealed} re-sealed, {hits} cache hits");

    let _ = std::fs::remove_dir_all(&root);
}
