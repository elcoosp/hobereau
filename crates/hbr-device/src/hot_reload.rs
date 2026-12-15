//! The hot-reload gate (HM-96 slice a, spike S5's go — see
//! `docs/adr/0029-s5-hot-reload-debug-dylib.md`): the prototype lane
//! is simulator and macOS destinations in debug configurations only,
//! so every reload flow passes through
//! [`gate_hot_reload`] before anything contacts an agent — device
//! destinations refuse typed (`HBR-1630`), release configurations
//! refuse typed (`HBR-1631`), and an unnamed platform refuses too
//! (the gate cannot verify the destination rides the simulator/macOS
//! lane, so it fail-closes). The socket transport and the
//! recompile-deliver loop (A2) are slice b.
//!
//! Plan pin, quoted verbatim from `milestones/HM-96.md`:
//!
//! > **A3** "Hot reload is refused with a typed diagnostic for device
//! > destinations and release configurations."

use crate::error::{DeviceError, DeviceResult};
use hbr_model::DestinationSpec;

/// Gates the hot-reload flow against the spike's scope (HM-96 A3):
/// the destination must name a simulator platform (the platform
/// model's `… Simulator` spellings) or macOS, and the configuration
/// must not carry release semantics (any configuration whose name
/// contains `release`, case-insensitive — the debug-dylib layout is
/// the unoptimized builds' shape, so an optimized product is not a
/// reload candidate).
///
/// # Errors
///
/// [`DeviceError::HotReloadReleaseRefused`] for a release-named
/// configuration; [`DeviceError::HotReloadDeviceRefused`] for a
/// device destination or an unnamed platform.
pub fn gate_hot_reload(spec: &DestinationSpec, configuration: &str) -> DeviceResult<()> {
    // The configuration gate first (the release refusal wins over the
    // platform check — an optimized build is not a reload candidate
    // regardless of where it would run).
    if configuration.to_lowercase().contains("release") {
        return Err(DeviceError::HotReloadReleaseRefused {
            detail: configuration.to_owned(),
        });
    }
    let platform = spec.platform.as_deref().unwrap_or_default();
    let simulator_or_macos = platform.ends_with("Simulator") || platform == "macOS";
    if !simulator_or_macos {
        let detail = if platform.is_empty() {
            "the destination does not name a platform".to_owned()
        } else {
            format!("{platform} is a device destination")
        };
        return Err(DeviceError::HotReloadDeviceRefused { detail });
    }
    Ok(())
}
