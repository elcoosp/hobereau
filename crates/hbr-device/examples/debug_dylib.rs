//! The HM-96 runnable demo: the debug-dylib layout, the hot-reload
//! gate, and (slice b) the recompile-deliver loop — the
//! `ENABLE_DEBUG_DYLIB` product plans its stub executable plus
//! `<name>.debug.dylib` with the `@rpath` install name and the stub's
//! `@executable_path` rpath (the link argv fragments ride hbr-link's
//! real seam), the hot-reload gate refuses device destinations and
//! release configurations with the typed diagnostics, and the loop
//! recompiles a changed file through the real compile/link seams and
//! delivers the replacement dylib to the fake agent over a REAL
//! Unix-domain socket (the `hot-reload-v1` protocol end to end).
//! Uses fakes on Linux (the scripted build driver and the fake agent;
//! the socket and the framing are real).
//!
//! Run: `cargo run -p hbr-device --example debug_dylib`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;

use hbr_device::fake_agent::{AgentFault, FakeAgent};
use hbr_device::reload::{AgentSocketLink, HotReloadRunner, ReloadPlan};
use hbr_device::{DeviceError, gate_hot_reload};
use hbr_fixtures::{FakeDriver, ScriptStep};
use hbr_link::{debug_dylib_layout, dylib_link_argv, stub_link_argv};
use hbr_model::DestinationSpec;

fn spec(platform: &str) -> DestinationSpec {
    DestinationSpec {
        platform: Some(platform.to_owned()),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some("iPhone 15".to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    }
}

fn main() {
    // The A1 layout: the stub keeps the product name, the code moves
    // into the sibling .debug.dylib, the install name is rpath-form.
    let layout = debug_dylib_layout("OvernightTextEditor").expect("the layout plans");
    println!("stub:  <bundle>/{}", layout.stub_path);
    println!("dylib: <bundle>/{}", layout.dylib_path);
    println!("install name: {}", layout.dylib_install_name);
    println!("stub rpath:   {}", layout.stub_rpath);
    println!("dylib link: {}", dylib_link_argv(&layout).join(" "));
    println!(
        "stub link:  {}",
        stub_link_argv(
            &layout,
            Path::new("Intermediates/OvernightTextEditor.build/Debug-iphonesimulator/OvernightTextEditor.build/Objects-normal/arm64/OvernightTextEditor.debug.dylib"),
        )
        .join(" ")
    );

    // The A3 gate: simulator Debug reloads; device and release
    // refuse typed.
    for (platform, config) in [
        ("iOS Simulator", "Debug"),
        ("iOS", "Debug"),
        ("iOS Simulator", "Release"),
    ] {
        match gate_hot_reload(&spec(platform), config) {
            Ok(()) => println!("{platform} / {config}: reloads"),
            Err(
                err @ (DeviceError::HotReloadDeviceRefused { .. }
                | DeviceError::HotReloadReleaseRefused { .. }),
            ) => {
                println!("{platform} / {config}: {err}");
            }
            Err(err) => unreachable!("only the two typed refusals: {err:?}"),
        }
    }

    // The A2 loop: recompile a changed file into the replacement dylib
    // and deliver it to the fake agent over the real socket protocol.
    // The scripted build driver "compiles" the module's objects and
    // "links" the dylib; the fake agent listens on a Unix socket in
    // the temp tree and journals what arrives.
    let scratch = std::env::temp_dir().join("hbr-debug-dylib-example");
    std::fs::create_dir_all(&scratch).expect("the scratch tree creates");
    let socket = scratch.join("agent.sock");
    let agent = Arc::new(FakeAgent::listen(&socket).expect("the fake agent listens"));
    let server = thread::spawn({
        let agent = Arc::clone(&agent);
        move || agent.serve(AgentFault::None)
    });

    let module_dir = "build/iphonesimulator/OvernightTextEditor";
    let dylib_rel = format!("{module_dir}/OvernightTextEditor.debug.dylib");
    let dylib_bytes =
        b"the replacement dylib body the fake ld link writes (example bytes)".to_vec();
    let driver = Arc::new(FakeDriver::new(vec![
        ScriptStep::new(
            &["swiftc", "-module-name"],
            hbr_exec::ToolResponse::plain(0, "", ""),
        )
        .creates(
            format!("{module_dir}/Sources/OvernightTextEditor/main.o"),
            b"obj-main".to_vec(),
        )
        .creates(
            format!("{module_dir}/Sources/OvernightTextEditor/View.o"),
            b"obj-view".to_vec(),
        ),
        ScriptStep::new(&["ld", "-o"], hbr_exec::ToolResponse::plain(0, "", ""))
            .creates(dylib_rel.clone(), dylib_bytes.clone()),
    ]));

    let mut settings = BTreeMap::new();
    settings.insert(
        "OTHER_SWIFT_FLAGS".to_owned(),
        "-enable-implicit-dynamic -enable-private-imports".to_owned(),
    );
    let plan = ReloadPlan {
        root: scratch.clone(),
        spec: spec("iOS Simulator"),
        configuration: "Debug".to_owned(),
        product_name: "OvernightTextEditor".to_owned(),
        changed_file: "Sources/OvernightTextEditor/View.swift".to_owned(),
        sources: vec![
            "Sources/OvernightTextEditor/main.swift".to_owned(),
            "Sources/OvernightTextEditor/View.swift".to_owned(),
        ],
        module_dir: module_dir.to_owned(),
        triple: "arm64-apple-ios13.0-simulator".to_owned(),
        min_os: "13.0".to_owned(),
        arch: "arm64".to_owned(),
        platform: "ios-simulator".to_owned(),
        sdk_root: None,
        toolchain_fingerprint: "fp-example".to_owned(),
        settings,
        ld_path: PathBuf::from("ld"),
        agent_socket: socket.clone(),
    };

    let driver_dyn: Arc<dyn hbr_exec::ToolDriver> = driver.clone();
    let runner = HotReloadRunner::new(driver_dyn);
    let mut link = AgentSocketLink::connect(&socket).expect("the agent socket connects");
    let report = runner
        .reload(&plan, &mut link)
        .expect("the recompile-deliver loop delivers");
    server
        .join()
        .expect("the agent thread joins")
        .expect("the agent served cleanly");

    println!("changed: {}", report.changed_file);
    println!("replacement: {}", report.dylib_name);
    println!("install name: {}", report.dylib_install_name);
    println!("delivered: {} bytes", report.delivered_bytes);
    println!("digest: {}...", &report.digest[..16]);
    let hello = agent.hello().expect("the agent received the hello");
    println!(
        "agent journal: {} ops, hello app={} dylib={} size={}",
        agent.ops().len(),
        hello.app,
        hello.dylib,
        hello.size
    );
    let _ = std::fs::remove_file(&socket);
    println!("reload complete (fakes; the real swiftc/ld/agent ride the simulator lane)");
}
