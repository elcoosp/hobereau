//! The HM-123 security-audit demo (`cargo run -p xtask --example
//! security_audit`): the full audit check over the real tree — the A1
//! STRIDE matrix with every entry point existence-resolved to its test
//! or fuzz target, the A3 supply-chain vet coverage and the A4
//! release-artifact supply wiring — plus the archive-extraction
//! hardening's real seams exercised over fakes on Linux (the tar member
//! audit refusing a hostile listing, the zip record boundary refusing
//! the traversal and symlink-escape shapes).

use std::path::Path;

use hbr_exec::ToolResponse;
use hbr_fixtures::{FakeDriver, ScriptStep};

fn main() -> std::process::ExitCode {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("xtask sits one level under the repo root")
        .to_path_buf();

    // The full audit check over the real tree (A1 matrix + A3 vet + A4
    // release wiring).
    let report = match xtask::security::check(&root) {
        Ok(report) => report,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!(
        "security-check ok: {} entry points ({} fuzz-covered, {} test-covered), \
         vet: {} exempted, {} audited, release supply checks verified: {}",
        report.entries_checked,
        report.fuzz_covered,
        report.test_covered,
        report.vet_exempted,
        report.vet_audited,
        report.release_checks,
    );
    for surface in [
        xtask::security::Surface::RepoContents,
        xtask::security::Surface::RemoteCache,
        xtask::security::Surface::DownloadedBinaries,
        xtask::security::Surface::NetworkApis,
        xtask::security::Surface::Environment,
    ] {
        println!(
            "  surface {:?}: {} entry points",
            surface,
            report.surface_entries(surface)
        );
    }

    // The A2 hardening over fake archives on Linux: the tar member
    // audit refuses the hostile listing (the shape a malicious release
    // archive would produce) before any extraction.
    match hbr_cli::upgrade::audit_tar_members("hobereau\n/etc/evil\n") {
        Ok(()) => {
            eprintln!("the tar audit accepted an absolute member path");
            return std::process::ExitCode::FAILURE;
        }
        Err(error) => println!("  tar audit refused: {error}"),
    }
    // ...and accepts the honest release layout.
    match hbr_cli::upgrade::audit_tar_members("hobereau\n") {
        Ok(()) => println!("  tar audit accepted the honest listing"),
        Err(error) => {
            eprintln!("the tar audit refused an honest listing: {error}");
            return std::process::ExitCode::FAILURE;
        }
    }

    // The zip record boundary: a hostile container rendered by the
    // crate's own engine (the honest writer never produces these names)
    // refuses at the record layer.
    let hostile = render_hostile_zip();
    let scratch = std::env::temp_dir().join(format!(
        "hobereau-security-audit-example-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&scratch);
    let zip_path = scratch.join("hostile.zip");
    std::fs::write(&zip_path, &hostile).expect("the hostile container writes");
    match hbr_dist::read_zip(Path::new(&zip_path)) {
        Ok(_) => {
            eprintln!("the zip reader accepted a traversal entry");
            let _ = std::fs::remove_dir_all(&scratch);
            return std::process::ExitCode::FAILURE;
        }
        Err(error) => println!("  zip record boundary refused: {error}"),
    }
    let _ = std::fs::remove_dir_all(&scratch);

    // The FakeDriver e2e: the real apply path audits the downloaded
    // archive's members through the seam and the extraction never spawns.
    let root_tmp = std::env::temp_dir().join(format!(
        "hobereau-security-audit-example-root-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(root_tmp.join(".hobereau/tmp/upgrade"));
    let driver = std::sync::Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["curl", "-fsSL"],
            ToolResponse::plain(
                0,
                br#"{"tag_name":"v9.9.9","name":"v9.9.9"}"#.to_vec(),
                Vec::new(),
            ),
        )
        .creates(
            ".hobereau/tmp/upgrade/hobereau-archive.tar.gz",
            b"tar gz bytes".to_vec(),
        ),
        ScriptStep::new(
            &["tar", "-tvzf"],
            ToolResponse::plain(0, b"hobereau\n/etc/evil\n".to_vec(), Vec::new()),
        ),
        ScriptStep::new(
            &["tar", "-xzf"],
            ToolResponse::plain(0, Vec::new(), Vec::new()),
        ),
    ]));
    let mut env = std::collections::BTreeMap::new();
    env.insert("HOME".to_owned(), root_tmp.display().to_string());
    let driver_dyn: std::sync::Arc<dyn hbr_exec::ToolDriver> = driver.clone();
    match hbr_cli::upgrade::upgrade(&root_tmp, &env, &driver_dyn, true) {
        Ok(_) => {
            eprintln!("the apply path accepted a hostile archive");
            let _ = std::fs::remove_dir_all(&root_tmp);
            return std::process::ExitCode::FAILURE;
        }
        Err(error) => {
            let refused_before_extraction = driver
                .invocations()
                .iter()
                .all(|request| !request.argv.contains(&"-xzf".to_owned()));
            println!(
                "  apply path refused before extraction: {error} (extraction spawned: {})",
                !refused_before_extraction
            );
        }
    }
    let _ = std::fs::remove_dir_all(&root_tmp);

    println!("security-audit example done: the seams refuse the hostile shapes");
    std::process::ExitCode::SUCCESS
}

/// Renders a one-entry zip carrying an escaping symlink through the
/// crate's own deterministic engine — exactly what a hostile archive
/// reaches through on the real public surface (`write_zip` records a
/// tree's real links verbatim; the reader must refuse them at the
/// record boundary, HM-123 A2).
fn render_hostile_zip() -> Vec<u8> {
    let scratch = std::env::temp_dir().join(format!(
        "hobereau-security-audit-example-tree-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&scratch);
    std::fs::write(scratch.join("Info.plist"), b"<plist/>").expect("the plist writes");
    #[cfg(unix)]
    std::os::unix::fs::symlink("/etc/passwd", scratch.join("evil"))
        .expect("the escaping link creates");
    let zip_path = scratch.join("out.zip");
    hbr_dist::write_zip(Path::new(&zip_path), Path::new(&scratch), "Payload")
        .expect("the container writes");
    let bytes = std::fs::read(&zip_path).expect("the container reads");
    let _ = std::fs::remove_dir_all(&scratch);
    bytes
}
