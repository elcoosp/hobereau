//! The HM-89 runnable demo (`examples/device_replay.rs`): the
//! physical-device path end to end on this host — the recorded
//! devicectl JSON parses, the selection resolves by UDID/ECID/name,
//! the profile gate accepts and refuses, and the native installer
//! completes an .ipa install through the recorded
//! usbmuxd/AFC/`installation_proxy` protocol replay. Run with:
//!
//! ```sh
//! cargo run -p hbr-device --example device_replay
//! ```

use hbr_device::{
    DeviceError, DeviceSelector, NativeInstaller, ReplayLink, gate_profile_for_device,
    parse_devicectl_install_json, parse_devicectl_launch_json, parse_devicectl_list_json,
    select_device,
};

/// The recorded fixtures (see `fixtures/device/provenance.md`).
const DEVICECTL_DEVICES: &str = include_str!("../../../fixtures/device/devicectl-devices.json");
const DEVICECTL_INSTALL: &str = include_str!("../../../fixtures/device/devicectl-install.json");
const DEVICECTL_LAUNCH: &str = include_str!("../../../fixtures/device/devicectl-launch.json");
const USBMUX_INSTALL: &str = include_str!("../../../fixtures/device/usbmux-install.json");
const PROFILE: &[u8] =
    include_bytes!("../../hbr-sign/tests/fixtures/hm81/profile_development.mobileprovision");

fn main() {
    // 1. The list verb's recorded JSON parses into typed records.
    let list = parse_devicectl_list_json(DEVICECTL_DEVICES).expect("the list parses");
    println!(
        "the recorded devicectl list carries {} devices:",
        list.devices.len()
    );
    for device in &list.devices {
        println!(
            "  {} — name {:?}, UDID {}, ECID {}, tunnel {}",
            device.identifier,
            device
                .properties
                .name
                .clone()
                .unwrap_or_else(|| "(no name)".to_owned()),
            device
                .hardware
                .udid
                .clone()
                .unwrap_or_else(|| "(no udid)".to_owned()),
            device
                .hardware
                .ecid
                .map_or_else(|| "(no ecid)".to_owned(), |ecid| ecid.to_string()),
            device
                .connection
                .tunnel_state
                .clone()
                .unwrap_or_else(|| "(no tunnel)".to_owned()),
        );
    }

    // 2. The selection: UDID resolves uniquely; a shared name refuses
    //    with the candidates.
    let udid = "00001234-0001234A3C03401E";
    let selected = select_device(&list.devices, &DeviceSelector::Udid(udid.to_owned()))
        .expect("the exact UDID resolves");
    println!("selected {udid} → coredevice {}", selected.identifier);
    let ambiguous = include_str!("../../../fixtures/device/devicectl-ambiguous.json");
    let ambiguous_list = parse_devicectl_list_json(ambiguous).expect("the ambiguous list parses");
    match select_device(
        &ambiguous_list.devices,
        &DeviceSelector::Name("iPhone SE".to_owned()),
    ) {
        Err(DeviceError::SelectionAmbiguous { candidates }) => {
            println!(
                "the shared name refuses with {} candidates:",
                candidates.len()
            );
            for candidate in &candidates {
                println!("  {} ({})", candidate.udid, candidate.name);
            }
        }
        _ => panic!("the shared name is ambiguous in the recorded fixture"),
    }

    // 3. The install and launch verbs' recorded JSON parses.
    let install = parse_devicectl_install_json(DEVICECTL_INSTALL).expect("the install parses");
    let app = install.installed_app.expect("the install names the app");
    println!(
        "the recorded install reports {} at {}",
        app.bundle_id,
        app.installation_url.clone().unwrap_or_default()
    );
    let launch = parse_devicectl_launch_json(DEVICECTL_LAUNCH).expect("the launch parses");
    let process = launch.process.expect("the launch names the process");
    println!(
        "the recorded launch reports pid {} running {}",
        process.process_identifier.unwrap_or_default(),
        process.executable.clone().unwrap_or_default()
    );

    // 4. The profile gate: the profile containing the UDID passes; one
    //    that does not refuses before any verb contacts the device.
    let document = gate_profile_for_device(PROFILE, "00001111-002233445566778899AABBCC")
        .expect("the provisioned UDID passes the gate");
    println!(
        "the profile gate accepted {:?} for the provisioned UDID",
        document.name
    );
    let refusal = gate_profile_for_device(PROFILE, udid).expect_err("the other UDID refuses");
    println!("the profile gate refused: {refusal}");
    println!(
        "  remediation: {}",
        refusal
            .diagnostic()
            .remediation()
            .lines()
            .next()
            .unwrap_or_default()
    );

    // 5. The native install path (spike-S6 go): the .ipa rides the
    //    recorded usbmuxd/AFC/installation_proxy protocol replay.
    let link = ReplayLink::from_frame_log(USBMUX_INSTALL).expect("the frame log parses");
    let mut installer = NativeInstaller::new(link, 2, 49152, 49153);
    let ipa: Vec<u8> = b"PK\x03\x04 runner.ipa bytes".to_vec();
    let report = installer
        .install(&ipa, "Runner.ipa")
        .expect("the protocol replay installs");
    println!(
        "the native install staged {} bytes at {} (progress {:?}, complete: {})",
        report.staged_bytes, report.staged_path, report.progress, report.complete
    );

    // 6. The real daemon edge: this sandbox carries no /var/run/usbmuxd,
    //    so the socket link reports the typed refusal (the macOS or
    //    usbmuxd-equipped Linux host is the real lane).
    match hbr_device::UsbmuxdSocketLink::connect() {
        Ok(_socket) => println!("a usbmuxd daemon answered on this host"),
        Err(error) => println!("the real daemon edge is not runnable here: {error}"),
    }
}
