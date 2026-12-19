//! HM-03 A3 integration test: "cargo test --workspace --benches passes on a
//! clean Linux checkout (the hbr-fs bench fixture builds every directory it
//! writes into)." The test compiles the very module the `fs` bench uses and
//! runs its fixture builder (finding F2), so a bench fixture that stops
//! building its directories fails the suite even where benches do not run.

#[path = "../benches/fixture.rs"]
mod fixture;

#[test]
fn a3_bench_fixture_builds_every_directory_it_writes_into() {
    let root = fixture::fixture_root();
    assert!(
        root.join("src/app/main.swift").is_file(),
        "src/app is built for src/app/main.swift"
    );
    assert!(
        root.join("src/lib/util.swift").is_file(),
        "src/lib is built for src/lib/util.swift"
    );
    let _ = std::fs::remove_dir_all(&root);
}
