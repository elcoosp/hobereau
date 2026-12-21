//! The HM-129 build-farm demo (slice a: the worker agent, runnable on
//! Linux): a real toolchain layout is built on disk (tools and an SDK
//! tree under a temp developer dir — the host stand-in), enrolled
//! through the REAL `hbr-toolchain` probe + fingerprint seams, and the
//! agent's advertisement is matched against action requirements: the
//! matching action is accepted, the one whose toolchain moved is
//! refused typed (`HBR-1916` — the worker-side mirror of the pool
//! selector's `HBR-1915`).
//!
//! Run it from the repository root:
//!
//! ```sh
//! cargo run -p hbr-remote --example build_farm
//! ```

use std::collections::BTreeMap;
use std::fs;

use hbr_remote::exec::{PROPERTY_SDK_FINGERPRINT, PROPERTY_TOOLCHAIN_FINGERPRINT};
use hbr_remote::worker::WorkerAgent;
use hbr_toolchain::Fingerprints;
use hbr_toolchain::probe;

/// The driver the probe must never call: the `DEVELOPER_DIR`
/// resolution runs zero tool invocations; any call is a contract breach.
struct NoTools;

impl hbr_exec::ToolDriver for NoTools {
    fn run(
        &self,
        _req: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        panic!("the probe must not invoke tools when DEVELOPER_DIR is set");
    }
}

fn main() {
    // The probed host stand-in: a real tree on disk (the fingerprint
    // walk hashes these files; nothing about the enrollment is faked
    // beyond which files a beta host would carry).
    let developer_dir = tempfile::tempdir().expect("developer dir created");
    let root = developer_dir.path().to_path_buf();
    let bin = root.join("Toolchains/XcodeDefault.xctoolchain/usr/bin");
    fs::create_dir_all(&bin).expect("bin dir created");
    for tool in ["swiftc", "clang", "ld"] {
        fs::write(bin.join(tool), format!("#!/bin/sh\necho {tool}\n")).expect("tool written");
    }
    let sdk = root.join("Platforms/MacOSX.platform/Developer/SDKs/MacOSX26.2.sdk");
    fs::create_dir_all(sdk.join("System/Library/CoreServices")).expect("sdk tree created");
    fs::write(
        sdk.join("System/Library/CoreServices/SystemVersion.plist"),
        b"<plist><string>macOS 26.2</string></plist>",
    )
    .expect("sdk version written");

    // The enrollment: one real probe + one real sorted-digest walk.
    let mut env = BTreeMap::new();
    env.insert("DEVELOPER_DIR".to_owned(), root.display().to_string());
    let layout = probe::probe(&env, &NoTools).expect("the host probes");
    let agent = WorkerAgent::probe(&layout).expect("the worker enrolls");
    println!("worker enrolled; advertised platform properties:");
    for (name, value) in agent.advertises() {
        println!("  {name} = {}...", &value[..12.min(value.len())]);
    }

    // The matching action: the pool dispatches it and the agent accepts.
    let matching = agent.advertises();
    agent
        .accept(&matching)
        .expect("the matching action executes on this worker");
    println!("action requiring the enrolled fingerprints: accepted");

    // The moved toolchain: the farm's images rebuilt, this worker not
    // re-enrolled yet — the action is refused typed (HBR-1916).
    let moved = vec![(
        PROPERTY_TOOLCHAIN_FINGERPRINT.to_owned(),
        String::from("0000moved-toolchain"),
    )];
    let moved_sdk = vec![(
        PROPERTY_SDK_FINGERPRINT.to_owned(),
        String::from("0000moved-sdk"),
    )];
    for (label, required) in [("moved toolchain", moved), ("moved SDK", moved_sdk)] {
        match agent.accept(&required) {
            Ok(()) => println!("action requiring the {label} digest: accepted"),
            Err(error) => println!(
                "action requiring the {label} digest: refused — {error} \
                 (the pool re-dispatches to a matching worker)"
            ),
        }
    }

    // The replay path: the nightly probe posts the digests, the agent
    // restarts from them without re-walking the trees.
    let replay = WorkerAgent::from_fingerprints(Fingerprints {
        toolchain: agent.fingerprints().toolchain.clone(),
        sdk: agent.fingerprints().sdk.clone(),
    });
    assert_eq!(replay.advertises(), agent.advertises());
    println!("replay enrollment carries the same advertisement");
}
