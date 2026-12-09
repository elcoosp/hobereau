//! HM-13 sign benchmarks (criterion, `sample_size(10)` per §10): the
//! full re-seal pass over a 64-resource bundle tree, the `CodeDirectory`
//! encode and the `SuperBlob` emit.

use std::hint::black_box;
use std::path::PathBuf;

use criterion::{Criterion, criterion_group, criterion_main};

use hbr_bundle::{BundlePlan, assemble};
use hbr_fixtures::macho_object;
use hbr_fs::FileCopy;
use hbr_model::{Platform, Product, Target};
use hbr_sign::{CodeDirectory, SpecialSlot, SuperBlob, reseal};

/// The HM-11 fixture set scaled to 64 nested resources.
fn wide_target() -> Target {
    let resources = (0..64)
        .map(|index| format!("Sources/HelloApp/Assets/group{}/res{index}.txt", index % 8))
        .collect();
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
        resources,
        deps: Vec::new(),
        settings: [(
            "INFOPLIST_KEY_CFBundleIdentifier".to_owned(),
            "dev.elcoosp.hello".to_owned(),
        )]
        .into_iter()
        .collect(),
    }
}

/// Assembles the wide bundle into a fresh scratch tree and returns the
/// app dir.
fn assembled_app(label: &str) -> PathBuf {
    let root = std::env::temp_dir().join(format!("hbr-sign-bench-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).expect("bench scratch is creatable");
    let target = wide_target();
    let executable = root.join("build/bin/HelloApp");
    std::fs::create_dir_all(executable.parent().expect("exe parent")).expect("exe dir");
    let mut exe_bytes = macho_object(b"bench __TEXT").expect("fixture fits");
    exe_bytes.resize(64 * 1024, 0xEE); // a 64 KiB code extent, not fixture-tiny
    std::fs::write(&executable, &exe_bytes).expect("exe written");
    for resource in &target.resources {
        let path = root.join(resource);
        std::fs::create_dir_all(path.parent().expect("resource parent")).expect("resource dir");
        std::fs::write(&path, format!("payload {resource}\n")).expect("resource written");
    }
    let plan =
        BundlePlan::for_target(&target, "build/bin/HelloApp".to_owned()).expect("plan lowers");
    assemble(&plan, &root, &FileCopy::new())
        .expect("bundle assembles")
        .app_dir
}

/// The full re-seal pass: resource walk, both hash families, plist
/// render, `CodeDirectory` emit and the sealed executable write.
fn bench_reseal(criterion: &mut Criterion) {
    let app_dir = assembled_app("reseal");
    let mut group = criterion.benchmark_group("sign");
    group.sample_size(10);
    group.bench_function("reseal_64_resources", |b| {
        b.iter(|| {
            let report = reseal(black_box(&app_dir)).expect("reseal succeeds");
            assert_eq!(report.code_slots, 16, "a 64 KiB code extent spans 16 pages");
        });
    });
    group.finish();
}

/// The `CodeDirectory` encode: header, identifier and 16+3 hash slots.
fn bench_code_directory(criterion: &mut Criterion) {
    let code_slots = (0..16).map(|index| {
        let mut hash = [0_u8; 32];
        hash[0] = index;
        hash
    });
    let special = [
        SpecialSlot::Info,
        SpecialSlot::Requirements,
        SpecialSlot::Resources,
    ]
    .into_iter()
    .map(|slot| {
        let lane = u8::try_from(slot.slot()).expect("slot ids fit u8");
        (slot, [lane; 32])
    })
    .collect();
    let directory = CodeDirectory::adhoc(
        "dev.elcoosp.hello",
        64 * 1024,
        special,
        code_slots.collect(),
    );
    let mut group = criterion.benchmark_group("sign");
    group.sample_size(10);
    group.bench_function("code_directory_encode_19_slots", |b| {
        b.iter(|| black_box(&directory).encode());
    });
    group.finish();
}

/// The `SuperBlob` emit: index layout, alignment padding and slot packing.
fn bench_superblob(criterion: &mut Criterion) {
    let superblob = SuperBlob {
        slots: vec![
            hbr_sign::Slot {
                kind: hbr_sign::blob::CSSLOT_CODEDIRECTORY,
                bytes: vec![0xAA; 1024],
            },
            hbr_sign::Slot {
                kind: hbr_sign::blob::CSSLOT_REQUIREMENTS,
                bytes: hbr_sign::blob::empty_requirements(),
            },
            hbr_sign::Slot {
                kind: hbr_sign::blob::CSSLOT_SIGNATURESLOT,
                bytes: hbr_sign::blob::empty_adhoc_wrapper(),
            },
        ],
    };
    let mut group = criterion.benchmark_group("sign");
    group.sample_size(10);
    group.bench_function("superblob_emit", |b| {
        b.iter(|| black_box(&superblob).emit());
    });
    group.finish();
}

criterion_group!(benches, bench_reseal, bench_code_directory, bench_superblob);
criterion_main!(benches);
