//! The HM-112 runnable demo (`examples/plugin_echo.rs`): a plugin
//! lifecycle end to end on Linux — declare a digest-pinned executable,
//! verify the digest, negotiate the protocol, perform one declared
//! action and materialize its declared outputs.
//!
//! The plugin here is a tiny `/bin/sh` script the example writes into a
//! scratch worktree (the Linux T2 posture — the same decision machinery
//! a real third-party executable rides, minus the macOS sandbox-exec
//! wrapper, ADR-0021 §3). Run with `cargo run -p hbr-plugin --example
//! plugin_echo` (exit 0).

use hbr_exec::RealDriver;
use hbr_fs::Digest;
use hbr_graph::Action as _;
use hbr_plugin::{Capability, GraphPluginAction, PluginActionSpec, PluginDeclaration, PluginHost};

fn main() {
    // The scratch worktree the demo runs in.
    let root = std::env::temp_dir().join(format!("hbr-plugin-echo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("Sources")).expect("sources dir");
    std::fs::write(root.join("Sources/App.swift"), "import Foundation\n").expect("input");

    // The plugin executable: it counts its spawns, answers the
    // `initialize` handshake with protocol version 1 and performs the
    // lint action by echoing the report content.
    let counter = root.join("counter.txt");
    let plugin = root.join("tools/lint-plugin.sh");
    std::fs::create_dir_all(plugin.parent().expect("tools dir")).expect("tools dir");
    std::fs::write(
        &plugin,
        format!(
            "#!/bin/sh\nread -r line\nc=$(cat '{c}' 2>/dev/null || echo 0)\necho $((c+1)) > '{c}'\ncase \"$line\" in\n  *perform*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{\"stdout\":\"lint done\",\"outputs\":[{{\"path\":\"build/lint-report.json\",\"content\":\"lint report v1\"}}]}}}}' ;;\n  *) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":0,\"result\":{{\"protocolVersion\":1,\"pluginVersion\":\"echo-0.1.0\",\"capabilities\":[\"lint\"]}}}}' ;;\nesac\n",
            c = counter.display()
        ),
    )
    .expect("plugin body");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&plugin, std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }

    // The declaration the `hobereau.toml` `[plugins.*]` table carries:
    // the local url, the pinned BLAKE3 digest, the granted capability
    // and the action's declared IO.
    let digest = Digest::of_file(&plugin).expect("plugin hashes").to_hex();
    let declaration = PluginDeclaration {
        name: "linter".to_owned(),
        url: "tools/lint-plugin.sh".to_owned(),
        digest: digest.clone(),
        capabilities: vec![Capability::Lint],
        actions: vec![PluginActionSpec {
            name: "lint-swift".to_owned(),
            capability: Capability::Lint,
            inputs: vec!["Sources/App.swift".to_owned()],
            outputs: vec!["build/lint-report.json".to_owned()],
        }],
    };

    let driver = RealDriver::new();

    // A1: the digest gate — flip the pin and the host refuses typed.
    let host = PluginHost::new(declaration.clone(), &root).expect("host");
    let handshake = host.handshake(&driver).expect("the digest matches");
    println!(
        "handshake: plugin {} speaks protocol {} ({})",
        host.name(),
        handshake.protocol_version,
        handshake.plugin_version.as_deref().unwrap_or("?")
    );

    // A2: the graph node — key from declared inputs + the plugin digest;
    // feed it through a scheduler and a second build is a cache hit.
    let action = GraphPluginAction::new(declaration.clone(), declaration.actions[0].clone(), &root)
        .expect("action");
    println!("action key: {}", action.key());
    let outcome = host
        .perform(
            &driver,
            &declaration.actions[0],
            &[("Sources/App.swift".to_owned(), digest)],
        )
        .expect("perform");
    for output in &outcome.outputs {
        let path = root.join(&output.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).expect("output dir");
        }
        hbr_fs::write_atomic(&path, &output.content).expect("output write");
        println!("output {}: {} bytes", output.path, output.content.len());
    }
    assert!(
        root.join("build/lint-report.json").is_file(),
        "the declared output materialized"
    );

    // The typed refusal, demonstrated: a digest that pins different
    // bytes never runs.
    let mut repinned = declaration.clone();
    repinned.digest = "9".repeat(64);
    let lying = PluginHost::new(repinned, &root).expect("host");
    let error = lying.handshake(&driver).expect_err("mismatch refuses");
    let diagnostic = error.diagnostic();
    println!(
        "refusal demo: {} — {}",
        diagnostic.code(),
        diagnostic.message()
    );

    let spawns = std::fs::read_to_string(&counter)
        .expect("counter")
        .trim()
        .parse::<u32>()
        .expect("counter");
    println!("plugin spawns so far: {spawns}");
    let _ = std::fs::remove_dir_all(&root);
    println!("plugin_echo: OK");
}
