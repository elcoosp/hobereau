//! The HM-96 slice-a pin suite (`hbr-device`, the hot-reload gate and
//! the spike ADR). Slice a ships the spike ADR (A4) and the typed
//! refusals (A3); the socket-transport lane (A2) is slice b.
//!
//! Plan pins, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A2** "hobereau hot recompiles a changed file into a replacement
//! > dylib and delivers it to the agent over the socket protocol (fake
//! > agent test)."
//!
//! > **A3** "Hot reload is refused with a typed diagnostic for device
//! > destinations and release configurations."
//!
//! > **A4** "A spike ADR documents viability and the supported Swift
//! > constructs."

use hbr_device::{DeviceError, gate_hot_reload};
use hbr_model::DestinationSpec;

/// The spike ADR (S5) the pin names: it exists, names the go/no-go
/// decision, and documents the supported Swift constructs.
const ADR: &str = include_str!("../../../docs/adr/0029-s5-hot-reload-debug-dylib.md");

fn sim_spec(platform: Option<&str>) -> DestinationSpec {
    DestinationSpec {
        platform: platform.map(str::to_owned),
        generic: false,
        variant: None,
        arch: None,
        device: None,
        name: Some("iPhone 15".to_owned()),
        id: None,
        os: Some("latest".to_owned()),
    }
}

/// **A4** "A spike ADR documents viability and the supported Swift
/// constructs." (T1): the ADR file exists, carries the spike's
/// decision (the go scope and the no-go fence), and names the
/// supported Swift constructs the spike studied (`@_dynamicReplacement`,
/// the `-enable-implicit-dynamic` and `-enable-private-imports`
/// frontend flags the previews engine builds with).
#[test]
fn a4_a_spike_adr_documents_viability_and_the_supported_swift_constructs() {
    assert!(ADR.contains("# ADR-0029"), "the ADR header is present");
    assert!(ADR.contains("Decision:"), "the decision is named");
    assert!(ADR.contains("go"), "the spike's verdict is recorded");
    for construct in [
        "_dynamicReplacement",
        "-enable-implicit-dynamic",
        "-enable-private-imports",
    ] {
        assert!(ADR.contains(construct), "the ADR documents `{construct}`");
    }
}

/// **A3** "Hot reload is refused with a typed diagnostic for device
/// destinations and release configurations." (T1): the gate refuses a
/// physical-device destination (`iOS`) typed
/// [`DeviceError::HotReloadDeviceRefused`] (HBR-1630), refuses the
/// release configuration typed
/// [`DeviceError::HotReloadReleaseRefused`] (HBR-1631), and accepts
/// the simulator destination in Debug.
#[test]
fn a3_hot_reload_is_refused_with_a_typed_diagnostic_for_device_destinations_and_release_configurations()
 {
    let ok = gate_hot_reload(&sim_spec(Some("iOS Simulator")), "Debug");
    ok.expect("the simulator Debug run reloads");

    let err = gate_hot_reload(&sim_spec(Some("iOS")), "Debug")
        .expect_err("the device destination refuses");
    assert!(
        matches!(err, DeviceError::HotReloadDeviceRefused { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1630);

    let err = gate_hot_reload(&sim_spec(Some("iOS Simulator")), "Release")
        .expect_err("the release configuration refuses");
    assert!(
        matches!(err, DeviceError::HotReloadReleaseRefused { .. }),
        "got: {err:?}"
    );
    assert_eq!(err.diagnostic().code().raw(), 1631);

    // macOS rides the same lane (the spike's scope: simulator and
    // macOS only), and the release refusal wins over the platform
    // check.
    gate_hot_reload(&sim_spec(Some("macOS")), "Debug").expect("macOS reloads");
    let err = gate_hot_reload(&sim_spec(Some("macOS")), "release")
        .expect_err("the release configuration refuses regardless of case");
    assert!(
        matches!(err, DeviceError::HotReloadReleaseRefused { .. }),
        "got: {err:?}"
    );

    // The un-named platform refuses too (the gate cannot verify the
    // destination rides the simulator/macOS lane).
    let err = gate_hot_reload(&sim_spec(None), "Debug").expect_err("the unnamed platform refuses");
    assert!(
        matches!(err, DeviceError::HotReloadDeviceRefused { .. }),
        "got: {err:?}"
    );
}
