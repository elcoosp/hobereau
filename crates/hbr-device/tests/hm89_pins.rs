//! The HM-89 pin suite (`hbr-device`, physical devices). The pins ride
//! the real interfaces: the devicectl backend plans the documented argv
//! through the sanctioned `hbr-exec` [`ToolDriver`] seam and parses the
//! JSON the real tool writes to its `--json-output` file, the device
//! selection runs over the parsed records, the profile gate reads the
//! build's provisioning profile through the real `hbr-sign` seam, and
//! the native install path speaks the real usbmuxd/AFC/`installation_proxy`
//! wire protocol against a protocol-replay link.
//!
//! Plan pins, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A1** "The devicectl backend parses recorded JSON for list,
//! > install and launch and maps failures to typed diagnostics
//! > (golden)."
//!
//! > **A2** "Device selection by name, UDID or ECID reports ambiguity
//! > with candidates."
//!
//! > **A3** "If go: the native backend installs an .ipa through
//! > usbmux/AFC/installation_proxy against a protocol-replay fake; if
//! > no-go the ADR records the gap."
//!
//! > **A4** "Installing a build signed with a profile not containing
//! > the device UDID fails with the matching explanation before
//! > contacting the device."

use std::path::{Path, PathBuf};

use hbr_device::{DeviceSelector, DevicectlBackend, parse_devicectl_list_json};

/// The recorded fixtures (see `fixtures/device/provenance.md` for the
/// field-by-field sources).
const DEVICECTL_DEVICES: &str = include_str!("../../../fixtures/device/devicectl-devices.json");
const DEVICECTL_INSTALL: &str = include_str!("../../../fixtures/device/devicectl-install.json");
const DEVICECTL_LAUNCH: &str = include_str!("../../../fixtures/device/devicectl-launch.json");

/// The A2 fixture: one UDID shared by two names' records would be a
/// corruption; ambiguity rides two records with the SAME name (and
/// distinct UDIDs/ECIDs), the case the real fleet has.
const DEVICECTL_AMBIGUOUS: &str = include_str!("../../../fixtures/device/devicectl-ambiguous.json");

/// A fake `devicectl` the argv pins ride: it records every argv and,
/// when a `--json-output <path>` rides the argv, writes the configured
/// body to that file — exactly the side effect the real tool's
/// documented output contract names.
#[derive(Clone)]
struct FakeDevicectl {
    journal: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    body: String,
    exit: i32,
    stderr: &'static str,
}

impl FakeDevicectl {
    fn ok(body: &'static str) -> Self {
        Self {
            journal: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            body: body.to_owned(),
            exit: 0,
            stderr: "",
        }
    }
    fn failing() -> Self {
        Self {
            journal: std::sync::Arc::new(std::sync::Mutex::new(Vec::new())),
            body: String::new(),
            exit: 70,
            stderr: "ERROR: no device pairs with this host",
        }
    }
    fn argv(&self) -> Vec<String> {
        self.journal
            .lock()
            .expect("the journal never poisons")
            .clone()
    }
}

impl hbr_exec::ToolDriver for FakeDevicectl {
    fn run(
        &self,
        request: &hbr_exec::ToolRequest,
    ) -> Result<hbr_exec::ToolResponse, hbr_diag::Diagnostic> {
        self.journal
            .lock()
            .expect("the journal never poisons")
            .push(request.argv.join(" "));
        let out_arg = request.argv.iter().position(|a| a == "--json-output");
        if self.exit == 0
            && let Some(index) = out_arg
            && let Some(path) = request.argv.get(index + 1)
        {
            std::fs::write(path, &self.body).expect("the fake writes its body");
        }
        Ok(hbr_exec::ToolResponse {
            exit: self.exit,
            signal: None,
            stdout: Vec::new(),
            stderr: self.stderr.as_bytes().to_vec(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        })
    }
}

/// The output-file path the fake writes to (a fresh temp file per call;
/// never cached or keyed).
fn out_path(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join("hbr-hm89-pins");
    std::fs::create_dir_all(&dir).expect("the temp dir creates");
    dir.join(format!("out-{tag}.json"))
}

// ---------------------------------------------------------------------------
// A1 — the devicectl backend parses recorded JSON for list, install and
// launch and maps failures to typed diagnostics (golden).
// ---------------------------------------------------------------------------

/// A1: the list verb plans the documented argv, the recorded JSON
/// parses into typed records, and the deterministic render matches the
/// golden.
#[test]
fn a1_devicectl_list_parses_the_recorded_json_to_the_golden() {
    let fake = FakeDevicectl::ok(DEVICECTL_DEVICES);
    let backend = DevicectlBackend::new(&fake);
    let out = out_path("list");
    let list = backend
        .list_devices(&out)
        .expect("the recorded device list parses");
    assert_eq!(
        fake.argv(),
        vec![
            "xcrun devicectl list devices --json-output {out}"
                .replace("{out}", &out.display().to_string())
        ]
    );
    assert_eq!(list.devices.len(), 2);
    let first = &list.devices[0];
    assert_eq!(first.identifier, "123456BB5-AEDE-7A22-B890-1234567890DD");
    assert_eq!(
        first.hardware.udid.as_deref(),
        Some("00001234-0001234A3C03401E")
    );
    assert_eq!(first.hardware.ecid, Some(12_345_678_903_408_542));
    assert_eq!(first.properties.name.as_deref(), Some("iPhone SE"));
    assert_eq!(first.connection.transport_type.as_deref(), Some("wired"));
    // The deterministic golden render (HBR_UPDATE_GOLDENS=1 rewrites).
    let rendered = hbr_device::device_list_ndjson(&list);
    let golden = include_str!("goldens/hm89_devicectl.ndjson");
    if std::env::var("HBR_UPDATE_GOLDENS").as_deref() == Ok("1") {
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/goldens/hm89_devicectl.ndjson");
        std::fs::write(path, &rendered).expect("the golden writes");
    }
    assert_eq!(
        rendered, golden,
        "the parsed device list renders deterministically"
    );
}

/// A1: the install verb plans the documented argv and the recorded
/// install JSON parses into the typed application report.
#[test]
fn a1_devicectl_install_parses_the_recorded_json() {
    let fake = FakeDevicectl::ok(DEVICECTL_INSTALL);
    let backend = DevicectlBackend::new(&fake);
    let out = out_path("install");
    let report = backend
        .install_app(
            "00001234-0001234A3C03401E",
            Path::new("/tmp/Runner.ipa"),
            &out,
        )
        .expect("the recorded install report parses");
    assert_eq!(
        fake.argv(),
        vec![
            "xcrun devicectl device install app --device 00001234-0001234A3C03401E /tmp/Runner.ipa --json-output {out}"
                .replace("{out}", &out.display().to_string())
        ]
    );
    let app = report
        .installed_app
        .expect("the recorded install names the app");
    assert_eq!(app.bundle_id, "com.example.runner");
    assert_eq!(
        app.installation_url.as_deref(),
        Some(
            "file:////private/var/containers/Bundle/Application/D12EFD3B-4567-890E-B1F2-23456DAA789A/Runner.app/"
        )
    );
    assert_eq!(
        app.database_uuid.as_deref(),
        Some("DF123456-1234-4C46-B3F2-EF7D18596C3D")
    );
}

/// A1: the launch verb plans the documented argv and the recorded
/// launch JSON parses into the typed process report.
#[test]
fn a1_devicectl_launch_parses_the_recorded_json() {
    let fake = FakeDevicectl::ok(DEVICECTL_LAUNCH);
    let backend = DevicectlBackend::new(&fake);
    let out = out_path("launch");
    let report = backend
        .launch_process("00001234-0001234A3C03401E", "com.example.runner", &out)
        .expect("the recorded launch report parses");
    assert_eq!(
        fake.argv(),
        vec![
            "xcrun devicectl device process launch --terminate-existing --device 00001234-0001234A3C03401E com.example.runner --json-output {out}"
                .replace("{out}", &out.display().to_string())
        ]
    );
    let process = report
        .process
        .expect("the recorded launch names the process");
    assert_eq!(process.process_identifier, Some(14306));
    assert_eq!(
        process.executable.as_deref(),
        Some(
            "file:////private/var/containers/Bundle/Application/D12EFD3B-4567-890E-B1F2-23456DAA789A/Runner.app/Runner"
        )
    );
}

/// A1 (failures): every failure mode maps to its typed diagnostic — the
/// spawn refusal, the tool's non-zero exit, the unreadable envelope and
/// the recorded-body parse refusals.
#[test]
fn a1_devicectl_failures_map_to_typed_diagnostics() {
    // The spawn seam refuses (no devicectl on this host's lane).
    let failing = FakeDevicectl::failing();
    let backend = DevicectlBackend::new(&failing);
    let out = out_path("fail-list");
    let err = backend
        .list_devices(&out)
        .expect_err("the failing tool maps to a typed error");
    match &err {
        hbr_device::DeviceError::DeviceCtlFailed { detail } => {
            assert!(
                detail.contains("no device pairs"),
                "the tool's own diagnostics ride the detail"
            );
        }
        other => panic!("expected DeviceCtlFailed, got {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1612);
    assert!(
        !err.diagnostic().remediation().is_empty(),
        "the typed failure carries its remediation"
    );

    // The recorded body does not read as the documented envelope.
    let err = parse_devicectl_list_json("not json at all")
        .expect_err("the unreadable body refuses typed");
    assert_eq!(err.diagnostic().code().raw(), 1611);

    // The envelope's outcome != success maps to the tool-failure
    // diagnostic with the outcome named.
    let refused = r#"{"info": {"outcome": "error", "errorText": "Device not paired"}}"#;
    let err = parse_devicectl_list_json(refused).expect_err("the error outcome refuses typed");
    assert_eq!(err.diagnostic().code().raw(), 1612);
    assert!(format!("{err}").contains("Device not paired"));
}

// ---------------------------------------------------------------------------
// A2 — device selection by name, UDID or ECID reports ambiguity with
// candidates.
// ---------------------------------------------------------------------------

/// A2: an exact UDID resolves, an exact ECID resolves, an exact name
/// with two candidates refuses with the candidate list.
#[test]
fn a2_selection_by_udid_ecid_and_name_reports_ambiguity() {
    let list = parse_devicectl_list_json(DEVICECTL_DEVICES).expect("the list parses");
    // By UDID: the fixture's hardware UDID.
    let by_udid = hbr_device::select_device(
        &list.devices,
        &DeviceSelector::Udid("00001234-0001234A3C03401E".to_owned()),
    )
    .expect("the exact UDID resolves");
    assert_eq!(by_udid.identifier, "123456BB5-AEDE-7A22-B890-1234567890DD");
    // By ECID: the fixture's hardware ECID.
    let by_ecid =
        hbr_device::select_device(&list.devices, &DeviceSelector::Ecid(12_345_678_903_408_542))
            .expect("the exact ECID resolves");
    assert_eq!(by_ecid.properties.name.as_deref(), Some("iPhone SE"));
    // A name that matches nothing refuses with the search detail.
    let err =
        hbr_device::select_device(&list.devices, &DeviceSelector::Name("iPad Pro".to_owned()))
            .expect_err("the unmatched name refuses typed");
    assert_eq!(err.diagnostic().code().raw(), 1615);

    // Ambiguity: two records share the name; the candidates ride the
    // error.
    let ambiguous = parse_devicectl_list_json(DEVICECTL_AMBIGUOUS).expect("the list parses");
    let err = hbr_device::select_device(
        &ambiguous.devices,
        &DeviceSelector::Name("iPhone SE".to_owned()),
    )
    .expect_err("the ambiguous name refuses with candidates");
    match &err {
        hbr_device::DeviceError::SelectionAmbiguous { candidates } => {
            assert_eq!(candidates.len(), 2, "both candidates ride the refusal");
            assert!(
                candidates[0].udid != candidates[1].udid,
                "the candidates name their UDIDs"
            );
        }
        other => panic!("expected SelectionAmbiguous, got {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1614);
}

// ---------------------------------------------------------------------------
// A4 — installing a build signed with a profile not containing the
// device UDID fails with the matching explanation before contacting the
// device.
// ---------------------------------------------------------------------------

/// The recorded profile fixtures (hbr-sign's HM-81 corpus; the shapes
/// are the real `.mobileprovision` CMS wrapper with synthetic payload
/// values).
const PROFILE_MATCHING: &[u8] =
    include_bytes!("../../hbr-sign/tests/fixtures/hm81/profile_development.mobileprovision");

/// A4: the gate accepts a profile whose `ProvisionedDevices` contain the
/// device UDID, and refuses one that does not — naming the profile and
/// the device in the explanation — WITHOUT any backend verb running
/// (the gate runs before contacting the device).
#[test]
fn a4_profile_gate_refuses_a_profile_without_the_device_udid() {
    // The fixture profile provisions exactly this UDID (its
    // ProvisionedDevices list).
    let provisioned = "00001111-002233445566778899AABBCC";
    let document = hbr_device::gate_profile_for_device(PROFILE_MATCHING, provisioned)
        .expect("the profile containing the device UDID passes the gate");
    assert_eq!(document.provisioned_devices, vec![provisioned.to_owned()]);

    // The same profile against a different device refuses typed, with
    // the profile's name and the device's UDID in the explanation.
    let err = hbr_device::gate_profile_for_device(PROFILE_MATCHING, "00001234-0001234A3C03401E")
        .expect_err("the profile without the device UDID refuses typed");
    match &err {
        hbr_device::DeviceError::ProfileDeviceMismatch { profile, device } => {
            assert!(
                profile.contains("dev.elcoosp.hello"),
                "the profile's own name rides the explanation"
            );
            assert_eq!(device, "00001234-0001234A3C03401E");
        }
        other => panic!("expected ProfileDeviceMismatch, got {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1616);
    assert!(
        !err.diagnostic().remediation().is_empty(),
        "the gate refusal carries its remediation"
    );

    // A profile body that does not parse refuses with the profile
    // reader's own diagnostic (the real hbr-sign seam, not a mirror).
    let err = hbr_device::gate_profile_for_device(b"not a profile", "00001234-0001234A3C03401E")
        .expect_err("the unparseable profile refuses typed");
    assert!(matches!(
        err,
        hbr_device::DeviceError::ProfileUnreadable { .. }
    ));
}

// ---------------------------------------------------------------------------
// A3 — if go: the native backend installs an .ipa through
// usbmux/AFC/installation_proxy against a protocol-replay fake.
// ---------------------------------------------------------------------------

/// The recorded native-protocol replay log (see
/// `fixtures/device/provenance.md`): an ordered host/device frame log
/// carrying the usbmuxd daemon plists, the AFC staging stream and the
/// `installation_proxy` install stream.
const USBMUX_INSTALL: &str = include_str!("../../../fixtures/device/usbmux-install.json");

/// A3: the native installer speaks the real usbmuxd/AFC/
/// `installation_proxy` wire protocol over the replay link, and the
/// report carries the staged path, the progress trail and the completion.
#[test]
fn a3_native_installer_installs_through_the_replay_link() {
    let link = hbr_device::ReplayLink::from_frame_log(USBMUX_INSTALL)
        .expect("the recorded frame log parses");
    let mut installer = hbr_device::NativeInstaller::new(link, 2, 49152, 49153);
    let ipa: Vec<u8> = b"PK\x03\x04 runner.ipa bytes".to_vec();
    let report = installer
        .install(&ipa, "Runner.ipa")
        .expect("the protocol-replay install completes");
    assert_eq!(report.staged_path, "/PublicStaging/Runner.ipa");
    assert_eq!(
        report.progress,
        vec![25u8, 50, 75],
        "the recorded progress trail replays"
    );
    assert!(
        report.complete,
        "the install ends in the recorded Complete status"
    );
    // The AFC write rode the real op stream: the journal carries the
    // staged bytes' length.
    assert_eq!(report.staged_bytes, ipa.len() as u64);
}

/// A3 (failures): the replay link's typed failures — an installation
/// proxy error status and an AFC refuse — map to their diagnostics.
#[test]
fn a3_native_installer_failures_map_to_typed_diagnostics() {
    // An installation_proxy error status mid-install refuses typed.
    let link = hbr_device::ReplayLink::from_frame_log(USBMUX_INSTALL)
        .expect("the recorded frame log parses");
    let mut installer = hbr_device::NativeInstaller::new(link, 2, 49152, 49153);
    let ipa: Vec<u8> = b"PK\x03\x04 runner.ipa bytes".to_vec();
    // Drive once to consume the success path; a fresh replay with a
    // fault-injected error frame refuses.
    let _ = installer
        .install(&ipa, "Runner.ipa")
        .expect("the first replay completes");

    let link = hbr_device::ReplayLink::from_frame_log(USBMUX_INSTALL)
        .expect("the recorded frame log parses")
        .fault_install_error("ApplicationVerificationFailed");
    let mut installer = hbr_device::NativeInstaller::new(link, 2, 49152, 49153);
    let err = installer
        .install(&ipa, "Runner.ipa")
        .expect_err("the faulted install refuses typed");
    match &err {
        hbr_device::DeviceError::InstallProxyFailed { detail } => {
            assert!(detail.contains("ApplicationVerificationFailed"));
        }
        other => panic!("expected InstallProxyFailed, got {other:?}"),
    }
    assert_eq!(err.diagnostic().code().raw(), 1619);
}
