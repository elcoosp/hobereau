//! The `hobereaud` binary (ADR-0009 names it; HM-56 delivers it): run the
//! serve loop against the process env until idle exit or `Stop`.

use std::collections::BTreeMap;

fn main() {
    let env: BTreeMap<String, String> = std::env::vars().collect();
    match hbr_daemon::serve_from_env(&env) {
        Ok(code) => std::process::exit(code),
        Err(error) => {
            let diagnostic = error.diagnostic();
            eprintln!("hobereaud: {}", diagnostic.message());
            eprintln!("  remediation: {}", diagnostic.remediation());
            std::process::exit(1);
        }
    }
}
