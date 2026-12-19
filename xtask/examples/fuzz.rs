//! The HM-118 fuzz-program demo (`cargo run -p xtask --example fuzz`):
//! the repository check over the real tree, the manifest inventory, and
//! every seed of every target replayed through the target's real public
//! parser seam on stable — the Linux-runnable fake of the libFuzzer run
//! (which rides the nightly CI lanes in `.github/workflows/fuzz.yml`).

fn main() -> std::process::ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf();

    // The A1 repository check over the real tree.
    let report = match xtask::fuzz::check(&root) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!(
        "fuzz-check ok: {} targets cover {} parser crates, {} allowlisted, \
         {} detected parser crates, {} seeds (max {} bytes)",
        report.targets_checked,
        report.covered_crates,
        report.allowlisted_crates,
        report.detected_parser_crates,
        report.seeds,
        report.max_seed_bytes,
    );

    // The manifest inventory: every target, its crates and its entries.
    let manifest = match xtask::fuzz::load_manifest(&root) {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!("\ntargets:");
    for target in &manifest.targets {
        println!(
            "  {:<16} crates: {} — {} entry(ies)",
            target.name,
            target.crates.join(", "),
            target.entries.len(),
        );
    }

    // The stable replay: every seed through the real parse seam.
    println!("\nseed replay (stable fake of the libFuzzer run):");
    let mut total = 0_usize;
    for target in &manifest.targets {
        match xtask::fuzz::replay_target(&root, &target.name) {
            Ok(count) => {
                println!("  {:<16} {} seed(s) replayed", target.name, count);
                total += count;
            }
            Err(error) => {
                eprintln!("  {}: {error}", target.name);
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    println!(
        "\n{total} seed(s) replayed through the real parser seams; \
              every outcome was a parse or a typed refusal, never a panic"
    );
    std::process::ExitCode::SUCCESS
}
