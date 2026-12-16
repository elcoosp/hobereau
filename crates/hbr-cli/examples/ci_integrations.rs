//! The HM-103 CI integrations demo: the provider config emission, the
//! `--ci` annotations and the Markdown step summary — all deterministic
//! bytes, no wall clock, no network. Run with `cargo run -p hbr-cli
//! --example ci_integrations`.

use hbr_cli::ci::{self, Provider};
use hbr_diag::Severity;

fn main() {
    // (1) `ci init` writes the provider config bytes; the demo writes the
    //     GitHub workflow into a scratch dir and prints its first lines.
    let root = std::env::temp_dir().join(format!("hbr-ci-demo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let report = ci::ci_init(&root, Provider::Github).expect("the ci init demo runs");
    println!("ci init github wrote: {:?}", report["written"]);
    let workflow = std::fs::read_to_string(root.join(".github/workflows/hobereau.yml"))
        .expect("the workflow exists");
    println!("--- the workflow's first 3 lines ---");
    for line in workflow.lines().take(3) {
        println!("{line}");
    }

    // (2) The annotations: the exact bytes the runner sees on stderr.
    println!("--- the annotations ---");
    println!(
        "{}",
        ci::annotation(
            Severity::Error,
            "HBR-0912",
            "resource App/Assets.xcassets compiles only through actool",
            Some("App/Assets.xcassets"),
            Some(3),
        )
    );
    println!(
        "{}",
        ci::annotation(
            Severity::Warning,
            "HBR-0906",
            "cache: 50% hit, ratio:ok\nsecond line",
            None,
            None,
        )
    );

    // (3) The step summary: the Markdown the runner attaches to the PR.
    let summary = ci::summary_markdown("doctor", 0, &[]);
    let summary_path = root.join("step-summary.md");
    std::fs::write(&summary_path, &summary).expect("the summary writes");
    println!("--- the summary ({}) ---", summary_path.display());
    print!("{summary}");

    // (4) The prefetch report schema (the coverage the CI log sees).
    let report = ci::PrefetchReport {
        wanted: 3,
        local_hits: 1,
        downloaded: 2,
        missed: vec!["hbr:v1:swiftc:deadbeef".to_owned()],
        quarantined: Vec::new(),
        jobs: 4,
        backend: "blob",
    };
    println!("the prefetch report schema: {}", report.to_json());

    let _ = std::fs::remove_dir_all(&root);
}
