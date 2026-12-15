//! The HM-96 slice-a runnable demo: the debug-dylib layout and the
//! hot-reload gate — the `ENABLE_DEBUG_DYLIB` product plans its stub
//! executable plus `<name>.debug.dylib` with the `@rpath` install
//! name and the stub's `@executable_path` rpath (the link argv
//! fragments ride hbr-link's real seam), and the hot-reload gate
//! refuses device destinations and release configurations with the
//! typed diagnostics while the simulator Debug lane reloads. Uses
//! fakes on Linux (the planning and the gate are pure); the socket
//! transport and the fake agent are slice b.
//!
//! Run: `cargo run -p hbr-device --example debug_dylib`.

use std::path::Path;

use hbr_device::{DeviceError, gate_hot_reload};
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
}
