//! HM-32 example: the release pipeline, run against fake artifacts.
//!
//! ```sh
//! cargo run -p xtask --example release_pipeline
//! ```
//!
//! Demonstrates the full HM-32 capability without building anything: a
//! scripted builder stages a release binary in a scratch root (the fake
//! runs on any OS, no Xcode or network), then the pipeline stages the
//! artifact, writes the `SHA256SUMS` manifest, renders the deterministic
//! `CycloneDX` SBOM from a fixture `Cargo.lock`, and runs the double-build
//! reproducibility verdict. The real pipeline (`cargo xtask release
//! build`) runs the same code over the `hbr-exec` `RealDriver` seam; CI
//! realizes the tag matrix in `.github/workflows/release.yml`.

use hbr_diag::Diagnostic;
use hbr_exec::{ToolRequest, ToolResponse};
use xtask::release::{self, BuildSpec, RELEASE_TARGETS};

/// A minimal `Cargo.lock` fixture — the SBOM shape over the workspace's
/// real lockfile is golden-pinned by `cargo test -p xtask --test release`.
const FIXTURE_LOCK: &str = "version = 4\n\
\n\
[[package]]\n\
name = \"hbr-cli\"\n\
version = \"0.1.0\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
\n\
[[package]]\n\
name = \"serde\"\n\
version = \"1.0.228\"\n\
source = \"registry+https://github.com/rust-lang/crates.io-index\"\n\
checksum = \"1111111111111111111111111111111111111111111111111111111111111111\"\n";

/// The fake host triple the scripted builder stages for (a plausible
/// Linux triple; the binary bytes are fakes — the demo runs on any OS).
const FAKE_HOST_TRIPLE: &str = "x86_64-unknown-linux-gnu";

fn main() {
    let scratch = std::env::temp_dir().join(format!("xtask-release-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).expect("scratch dir");
    let dist = scratch.join("dist");

    let spec = BuildSpec {
        tag: String::from("v0.1.0"),
        source_date_epoch: 1_700_000_000,
        package: "hbr-cli",
        binary: "hobereau",
    };
    println!(
        "release demo: tag {} (epoch {}, matrix {} targets)",
        spec.tag,
        spec.source_date_epoch,
        RELEASE_TARGETS.len(),
    );
    for target in RELEASE_TARGETS {
        println!("  matrix entry: {} ({})", target.triple, target.os);
    }

    // The scripted builder: every spawn "succeeds", and each `cargo
    // build` writes the same bytes for the fake host triple — the
    // double-build verdict therefore reports reproducible.
    let build_count = std::cell::Cell::new(0u32);
    let mut runner = |request: &ToolRequest| -> Result<ToolResponse, Diagnostic> {
        let builds = build_count.get() + 1;
        build_count.set(builds);
        if request.argv.first().map(String::as_str) == Some("cargo")
            && request.argv.get(1).map(String::as_str) == Some("build")
        {
            // The same target-relative layout `cargo build` produces —
            // `--target <triple>` nests under `target/<triple>/`, a bare
            // build lands at `target/release/` — so the fake satisfies
            // the real path logic for both the staged artifact and the
            // double-build verdict.
            let binary_path = match request
                .argv
                .iter()
                .position(|argument| argument == "--target")
                .and_then(|index| request.argv.get(index + 1))
            {
                Some(triple) => scratch
                    .join("target")
                    .join(triple)
                    .join("release")
                    .join("hobereau"),
                None => scratch.join("target").join("release").join("hobereau"),
            };
            std::fs::create_dir_all(binary_path.parent().expect("parent")).expect("target dir");
            std::fs::write(&binary_path, b"hobereau fake release bytes").expect("staged binary");
        }
        Ok(ToolResponse::plain(0, "", ""))
    };

    let artifact =
        release::build_artifact(&scratch, &spec, Some(FAKE_HOST_TRIPLE), &dist, &mut runner)
            .expect("the staged artifact");
    println!(
        "\nstaged artifact: {} ({} bytes)",
        artifact.name, artifact.bytes
    );

    let checksums = release::write_checksums(&dist).expect("the SHA256SUMS manifest");
    println!("\n{}:\n{checksums}", release::CHECKSUMS_FILE);

    let sbom = release::cyclonedx_sbom(
        &release::parse_cargo_lock(FIXTURE_LOCK).expect("the fixture lock parses"),
        "hobereau",
        "0.1.0",
    );
    println!(
        "\nSBOM: CycloneDX {} with {} components (deterministic — no timestamp, no serial)",
        sbom["specVersion"],
        sbom["components"].as_array().map_or(0, Vec::len),
    );

    let verdict = release::rebuild_check(&scratch, &spec, &mut runner).expect("the verdict");
    println!(
        "\nrebuild verdict: reproducible={} digests={} differing={:?}",
        verdict.reproducible, verdict.digests[0], verdict.differing,
    );
    println!("\nthe real pipeline: cargo xtask release build | checksums | sbom | rebuild-check");

    let _ = std::fs::remove_dir_all(&scratch);
}
