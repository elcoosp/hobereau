//! The HM-124 support-bundle demo (`cargo run -p hbr-cli --example
//! support_bundle`): the capability over fakes on Linux — the plan
//! (every file listed before anything is written), the write (the
//! manifest riding first in the zip), the redaction scan refusing a
//! poisoned entry, and the crash report capturing the backtrace and the
//! last 200 events. Nothing is ever sent anywhere.

use std::collections::BTreeMap;

use hbr_cli::support;

fn main() -> std::process::ExitCode {
    let scratch = std::env::temp_dir().join(format!(
        "hobereau-support-bundle-example-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&scratch);
    let mut env = BTreeMap::new();
    env.insert("HOME".to_owned(), scratch.display().to_string());
    env.insert("USER".to_owned(), "fixture-user".to_owned());
    env.insert(
        "HOBBEREAU_TOKEN".to_owned(),
        "fixture-secret-token".to_owned(),
    );

    // The A3 plan: every candidate listed, nothing written yet.
    let manifest = match support::plan_bundle(&scratch, &env, &[]) {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("{error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    println!(
        "plan ok: {} entries listed before writing (excluded: {:?})",
        manifest.entries.len(),
        manifest.excluded
    );

    // The A1 scan: a poisoned entry refuses before anything lands.
    let poisoned = support::BundleManifest {
        schema: support::BUNDLE_SCHEMA.to_owned(),
        entries: vec![support::BundleEntry {
            path: "poisoned.json".to_owned(),
            reason: "the leak shape".to_owned(),
            bytes: b"{\"token\": \"fixture-secret-token\"}".to_vec(),
        }],
        excluded: Vec::new(),
    };
    let redactor = support::env_redactor(&env);
    match support::assert_redacted(&poisoned, &redactor) {
        Ok(()) => {
            eprintln!("the scan accepted a poisoned bundle");
            return std::process::ExitCode::FAILURE;
        }
        Err(error) => println!("scan refused the poisoned entry: {error}"),
    }
    support::assert_redacted(&manifest, &redactor).expect("the honest plan passes");

    // The A3 write: the manifest rides FIRST in the zip.
    let (zip_path, written) =
        support::write_bundle(&manifest, &scratch.join("out")).expect("the write");
    println!(
        "write ok: {} (the manifest lists {} files, first in the zip)",
        zip_path.display(),
        written["entries"].as_array().map_or(0, Vec::len)
    );

    // The A2 crash report: backtrace + the last 200 events.
    let report =
        support::capture_crash_report(&scratch.join("crash"), None, "example fixture panic")
            .expect("the report writes");
    println!(
        "crash report ok: {} (carries HBR-0933, the internal-error diagnostic)",
        report.path.display()
    );
    let _ = std::fs::remove_dir_all(&scratch);
    println!("support-bundle example done: nothing was sent anywhere");
    std::process::ExitCode::SUCCESS
}
