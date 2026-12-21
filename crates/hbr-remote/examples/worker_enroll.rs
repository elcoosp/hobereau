//! The worker enrollment edge (HM-129 slice d): the in-image probe the
//! reference recipe (`tools/worker-image/recipe.pkr.hcl`) runs inside
//! the guest — the REAL `hbr-toolchain` probe + fingerprint walk over
//! the image's own toolchain and SDK trees, printed as the enrollment
//! record the T4 lane compares against the declared manifest through
//! [`hbr_remote::image::recipe_verdict`] (the replay path
//! `WorkerAgent::from_fingerprints` was built for: "the nightly probe
//! posts the digests").
//!
//! On a host without a discoverable toolchain the edge refuses with the
//! typed `HBR-1917` diagnostic — it never prints a guessed fingerprint.
//!
//! Run it (on a macOS host with Xcode, or inside the built image):
//!
//! ```sh
//! DEVELOPER_DIR=$(xcode-select -p) cargo run -p hbr-remote --example worker_enroll
//! ```

use std::collections::BTreeMap;

use hbr_diag::render_human;
use hbr_exec::RealDriver;
use hbr_remote::worker::WorkerAgent;

fn main() {
    // The §6-candidate env the probe reads (`DEVELOPER_DIR`, else one
    // `xcode-select -p` through the real driver).
    let env: BTreeMap<String, String> = std::env::vars().collect();
    let layout = match hbr_toolchain::probe(&env, &RealDriver::new()) {
        Ok(layout) => layout,
        Err(error) => {
            eprintln!("enrollment refused: {error}");
            std::process::exit(1);
        }
    };
    let agent = match WorkerAgent::probe(&layout) {
        Ok(agent) => agent,
        Err(error) => {
            eprintln!("enrollment refused: {}", render_human(&error.diagnostic()));
            std::process::exit(1);
        }
    };

    // The enrollment record: the sorted advertisement properties — the
    // exact values a pool selector would require and the worker would
    // advertise.
    let record = serde_json::json!({
        "schema": "worker-enrollment-record-v1",
        "properties": agent
            .advertises()
            .into_iter()
            .map(|(name, value)| serde_json::json!({ "name": name, "value": value }))
            .collect::<Vec<_>>(),
    });
    println!("{record}");
}
