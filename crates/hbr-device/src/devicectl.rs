//! The devicectl backend (HM-89): every verb the scope names builds its
//! documented argv — `xcrun devicectl …` — through the sanctioned
//! `hbr-exec` [`hbr_exec::ToolDriver`] seam (HM-07 A1: the only process
//! spawns live in hbr-exec) and parses the JSON the real tool writes to
//! its `--json-output` file. The recorded fixtures carry the real
//! output shapes (the field names below appear verbatim in the real
//! tool's output — see `fixtures/device/provenance.md` for the
//! sources); unknown fields parse tolerantly, undocumented mandatory
//! shapes refuse typed instead of guessing.
//!
//! Plan pin, quoted verbatim from `milestones/HM-89.md`:
//!
//! > **A1** "The devicectl backend parses recorded JSON for list,
//! > install and launch and maps failures to typed diagnostics
//! > (golden)."

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::error::{DeviceError, DeviceResult};

/// The argv0 every devicectl invocation rides (`xcrun`).
pub const DEVICECTL_ARGV0: &str = "xcrun";

/// The devicectl verb runner over any [`hbr_exec::ToolDriver`]: the
/// real spawn on the macOS lane, the scripted fake at the T2 lane.
pub struct DevicectlBackend<D: hbr_exec::ToolDriver> {
    driver: D,
}

/// The `{info: {outcome, ...}}` envelope every `--json-output` file
/// carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResponseInfo {
    /// The command outcome (`success` on success; any other value is a
    /// typed verb failure).
    pub outcome: String,
    /// The tool's run UUID (optional; the recorded envelopes carry it).
    pub tool_uuid: Option<String>,
    /// The tool's version string (optional).
    pub tool_version: Option<String>,
}

/// The parsed `devicectl list devices` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceList {
    /// The command envelope.
    pub info: ResponseInfo,
    /// One record per visible device, in the order the tool reported.
    pub devices: Vec<CoreDeviceRecord>,
}

/// One device record: the `identifier` (the `CoreDevice` UUID devicectl
/// addresses devices by), the visibility class and the three documented
/// property groups.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoreDeviceRecord {
    /// The `CoreDevice` identifier (`identifier`).
    pub identifier: String,
    /// The visibility class (`visibilityClass`, e.g. `default`).
    pub visibility_class: Option<String>,
    /// The `connectionProperties` group.
    pub connection: ConnectionProperties,
    /// The `deviceProperties` group.
    pub properties: DeviceProperties,
    /// The `hardwareProperties` group.
    pub hardware: HardwareProperties,
}

/// The `connectionProperties` group: pairing and tunnel state.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct ConnectionProperties {
    /// `pairingState` (e.g. `paired`).
    pub pairing_state: Option<String>,
    /// `transportType` (e.g. `wired` or `localNetwork`).
    pub transport_type: Option<String>,
    /// `tunnelState` (e.g. `connected`).
    pub tunnel_state: Option<String>,
    /// `authenticationType` (e.g. `manualPairing`).
    pub authentication_type: Option<String>,
    /// `lastConnectionDate` (the tool's own timestamp text).
    pub last_connection_date: Option<String>,
}

/// The `deviceProperties` group: name and software state.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct DeviceProperties {
    /// `name` (the user-visible device name).
    pub name: Option<String>,
    /// `bootState` (e.g. `booted`).
    pub boot_state: Option<String>,
    /// `developerModeStatus` (e.g. `enabled`).
    pub developer_mode_status: Option<String>,
    /// `ddiServicesAvailable` (the developer-disk-image services flag).
    pub ddi_services_available: Option<bool>,
    /// `osVersionNumber` (e.g. `17.0`).
    pub os_version_number: Option<String>,
    /// `osBuildUpdate` (the OS build string).
    pub os_build_update: Option<String>,
}

/// The `hardwareProperties` group: the stable identifiers.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct HardwareProperties {
    /// `udid` (the hardware UDID, e.g. `00001234-0001234A3C03401E`).
    pub udid: Option<String>,
    /// `ecid` (the decimal ECID).
    pub ecid: Option<u64>,
    /// `platform` (e.g. `iOS`).
    pub platform: Option<String>,
    /// `productType` (e.g. `iPhone14,3`).
    pub product_type: Option<String>,
    /// `marketingName` (the marketing device name).
    pub marketing_name: Option<String>,
    /// `hardwareModel` (the board model, e.g. `J617AP`).
    pub hardware_model: Option<String>,
    /// `serialNumber`.
    pub serial_number: Option<String>,
    /// `deviceType` (e.g. `iPhone`).
    pub device_type: Option<String>,
    /// `cpuType.name` (e.g. `arm64e`).
    pub cpu_type_name: Option<String>,
    /// `supportedDeviceFamilies` (the numeric family ids).
    pub supported_device_families: Vec<u64>,
}

/// The parsed `devicectl device install app` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallReport {
    /// The command envelope.
    pub info: ResponseInfo,
    /// The first installed application the result names.
    pub installed_app: Option<InstalledApplication>,
}

/// The `result.installedApplications[0]` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledApplication {
    /// `bundleID`.
    pub bundle_id: String,
    /// `databaseUUID`.
    pub database_uuid: Option<String>,
    /// `installationURL` (the device-side container URL).
    pub installation_url: Option<String>,
    /// `launchServicesIdentifier`.
    pub launch_services_identifier: Option<String>,
    /// `databaseSequenceNumber`.
    pub database_sequence_number: Option<u64>,
}

/// The parsed `devicectl device process launch` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchReport {
    /// The command envelope.
    pub info: ResponseInfo,
    /// The launched process the result names.
    pub process: Option<LaunchedProcess>,
}

/// The `result.process` entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchedProcess {
    /// `executable` (the device-side binary URL).
    pub executable: Option<String>,
    /// `processIdentifier` (the pid).
    pub process_identifier: Option<u32>,
}

/// The parsed `devicectl device info details` output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfoReport {
    /// The command envelope.
    pub info: ResponseInfo,
    /// The device record the result carries (the same shape the list
    /// verb reports per device).
    pub device: Option<CoreDeviceRecord>,
}

/// The parsed `devicectl device copy to` output (the envelope only:
/// the copy verb reports success through `info.outcome`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CopyReport {
    /// The command envelope.
    pub info: ResponseInfo,
}

impl<D: hbr_exec::ToolDriver> DevicectlBackend<D> {
    /// Builds the backend over `driver` (the real spawn on the macOS
    /// lane, the scripted fake at the T2 lane).
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// The shared spawn: the argv through the driver seam. The tool's
    /// spawn failure is the typed delegation refusal; a non-zero exit
    /// carries the tool's captured stderr in the typed verb failure.
    fn run(&self, argv: &[&str]) -> DeviceResult<()> {
        let request = hbr_exec::ToolRequest::new(argv, Path::new("."), "devicectl");
        let response =
            self.driver
                .run(&request)
                .map_err(|diagnostic| DeviceError::DeviceCtlUnavailable {
                    detail: diagnostic.message().to_owned(),
                })?;
        if response.exit != 0 {
            let stderr = String::from_utf8_lossy(&response.stderr);
            return Err(DeviceError::DeviceCtlFailed {
                detail: format!("devicectl exited {} with: {stderr}", response.exit),
            });
        }
        Ok(())
    }

    /// Lists the devices
    /// (`xcrun devicectl list devices --json-output <out>`): the tool
    /// writes the JSON envelope to `out`, which this verb reads back
    /// and parses.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DeviceCtlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceCtlFailed`] when the tool exits non-zero;
    /// [`DeviceError::DeviceCtlOutputUnreadable`] when the written file
    /// does not read as the documented envelope.
    pub fn list_devices(&self, out: &Path) -> DeviceResult<DeviceList> {
        let out_display = out.display().to_string();
        self.run(&[
            DEVICECTL_ARGV0,
            "devicectl",
            "list",
            "devices",
            "--json-output",
            &out_display,
        ])?;
        parse_devicectl_list_json(&read_output(out)?)
    }

    /// Installs the app bundle
    /// (`xcrun devicectl device install app --device <device> <app>
    /// --json-output <out>`). The `--device` value is whatever the
    /// caller resolved (UDID, ECID, `CoreDevice` identifier or name — the
    /// tool accepts all four; the profile gate and the typed selection
    /// run before this verb, HM-89 A4).
    ///
    /// # Errors
    ///
    /// [`DeviceError::DeviceCtlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceCtlFailed`] when the tool exits non-zero;
    /// [`DeviceError::DeviceCtlOutputUnreadable`] when the written file
    /// does not read as the documented envelope.
    pub fn install_app(&self, device: &str, app: &Path, out: &Path) -> DeviceResult<InstallReport> {
        let out_display = out.display().to_string();
        let app_display = app.display().to_string();
        self.run(&[
            DEVICECTL_ARGV0,
            "devicectl",
            "device",
            "install",
            "app",
            "--device",
            device,
            &app_display,
            "--json-output",
            &out_display,
        ])?;
        parse_devicectl_install_json(&read_output(out)?)
    }

    /// Launches the app
    /// (`xcrun devicectl device process launch --terminate-existing
    /// --device <device> <bundle-id> --json-output <out>`): the
    /// terminate-existing flag keeps the run flow deterministic on
    /// re-runs (the simulator flow's launch contract, HM-88 A2).
    ///
    /// # Errors
    ///
    /// [`DeviceError::DeviceCtlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceCtlFailed`] when the tool exits non-zero;
    /// [`DeviceError::DeviceCtlOutputUnreadable`] when the written file
    /// does not read as the documented envelope.
    pub fn launch_process(
        &self,
        device: &str,
        bundle_id: &str,
        out: &Path,
    ) -> DeviceResult<LaunchReport> {
        let out_display = out.display().to_string();
        self.run(&[
            DEVICECTL_ARGV0,
            "devicectl",
            "device",
            "process",
            "launch",
            "--terminate-existing",
            "--device",
            device,
            bundle_id,
            "--json-output",
            &out_display,
        ])?;
        parse_devicectl_launch_json(&read_output(out)?)
    }

    /// Reads the device details
    /// (`xcrun devicectl device info details --device <device>
    /// --json-output <out>`): the result carries the same record shape
    /// the list verb reports per device.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DeviceCtlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceCtlFailed`] when the tool exits non-zero;
    /// [`DeviceError::DeviceCtlOutputUnreadable`] when the written file
    /// does not read as the documented envelope.
    pub fn info_details(&self, device: &str, out: &Path) -> DeviceResult<InfoReport> {
        let out_display = out.display().to_string();
        self.run(&[
            DEVICECTL_ARGV0,
            "devicectl",
            "device",
            "info",
            "details",
            "--device",
            device,
            "--json-output",
            &out_display,
        ])?;
        parse_devicectl_info_json(&read_output(out)?)
    }

    /// Copies a file to the device's app-data container
    /// (`xcrun devicectl device copy to --device <device> --domain-type
    /// appDataContainer --domain-identifier <bundle> --source <src>
    /// --destination <dst> --json-output <out>`): the copy verb reports
    /// success through the envelope's outcome only.
    ///
    /// # Errors
    ///
    /// [`DeviceError::DeviceCtlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceCtlFailed`] when the tool exits non-zero;
    /// [`DeviceError::DeviceCtlOutputUnreadable`] when the written file
    /// does not read as the documented envelope.
    pub fn copy_to_device(
        &self,
        device: &str,
        bundle_id: &str,
        source: &Path,
        destination: &str,
        out: &Path,
    ) -> DeviceResult<CopyReport> {
        let out_display = out.display().to_string();
        let source_display = source.display().to_string();
        self.run(&[
            DEVICECTL_ARGV0,
            "devicectl",
            "device",
            "copy",
            "to",
            "--device",
            device,
            "--domain-type",
            "appDataContainer",
            "--domain-identifier",
            bundle_id,
            "--source",
            &source_display,
            "--destination",
            destination,
            "--json-output",
            &out_display,
        ])?;
        parse_devicectl_copy_json(&read_output(out)?)
    }
}

/// Reads the tool's `--json-output` file (the documented contract: the
/// subcommand writes the JSON file; stdout carries the human text).
fn read_output(out: &Path) -> DeviceResult<String> {
    std::fs::read_to_string(out).map_err(|error| DeviceError::DeviceCtlOutputUnreadable {
        detail: format!("{} does not read: {error}", out.display()),
    })
}

/// The shared envelope reader: the body must be a JSON object whose
/// `info` carries the `outcome`; a non-`success` outcome is the typed
/// verb failure carrying the tool's own error text.
fn parse_envelope(body: &str) -> DeviceResult<(ResponseInfo, Option<Value>)> {
    crate::check_json_size(body.len())
        .map_err(|detail| DeviceError::DeviceCtlOutputUnreadable { detail })?;
    let value: Value =
        serde_json::from_str(body).map_err(|error| DeviceError::DeviceCtlOutputUnreadable {
            detail: format!("the body does not parse as JSON: {error}"),
        })?;
    let object = value
        .as_object()
        .ok_or_else(|| DeviceError::DeviceCtlOutputUnreadable {
            detail: "the body is not a JSON object".to_owned(),
        })?;
    let info = object
        .get("info")
        .ok_or_else(|| DeviceError::DeviceCtlOutputUnreadable {
            detail: "the envelope carries no info object".to_owned(),
        })?;
    let outcome = info
        .get("outcome")
        .and_then(Value::as_str)
        .ok_or_else(|| DeviceError::DeviceCtlOutputUnreadable {
            detail: "the info object carries no outcome string".to_owned(),
        })?
        .to_owned();
    let tool_uuid = info
        .get("toolUUID")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let tool_version = info
        .get("toolVersion")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let response_info = ResponseInfo {
        outcome: outcome.clone(),
        tool_uuid,
        tool_version,
    };
    if outcome != "success" {
        let error_text = info
            .get("errorText")
            .and_then(Value::as_str)
            .unwrap_or("(the envelope names no errorText)");
        return Err(DeviceError::DeviceCtlFailed {
            detail: format!("outcome {outcome}: {error_text}"),
        });
    }
    Ok((response_info, object.get("result").cloned()))
}

/// Reads an optional string field.
fn optional_string(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Reads an optional boolean field.
fn optional_bool(value: &Value, key: &str) -> Option<bool> {
    value.get(key).and_then(Value::as_bool)
}

/// Reads an optional unsigned integer field.
fn optional_u64(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

/// Reads an optional unsigned integer field (narrowed to u32 for the
/// pids).
fn optional_u32(value: &Value, key: &str) -> Option<u32> {
    value
        .get(key)
        .and_then(Value::as_u64)
        .and_then(|n| u32::try_from(n).ok())
}

/// Reads the documented `connectionProperties` group (tolerant: absent
/// fields stay `None`).
fn parse_connection_properties(value: &Value) -> ConnectionProperties {
    ConnectionProperties {
        pairing_state: optional_string(value, "pairingState"),
        transport_type: optional_string(value, "transportType"),
        tunnel_state: optional_string(value, "tunnelState"),
        authentication_type: optional_string(value, "authenticationType"),
        last_connection_date: optional_string(value, "lastConnectionDate"),
    }
}

/// Reads the documented `deviceProperties` group (tolerant).
fn parse_device_properties(value: &Value) -> DeviceProperties {
    DeviceProperties {
        name: optional_string(value, "name"),
        boot_state: optional_string(value, "bootState"),
        developer_mode_status: optional_string(value, "developerModeStatus"),
        ddi_services_available: optional_bool(value, "ddiServicesAvailable"),
        os_version_number: optional_string(value, "osVersionNumber"),
        os_build_update: optional_string(value, "osBuildUpdate"),
    }
}

/// Reads the documented `hardwareProperties` group (tolerant). The
/// `cpuType` entry narrows to its `name` (the u64 `type`/`subType`
/// discriminator fields are the tool's internal machine encoding).
fn parse_hardware_properties(value: &Value) -> HardwareProperties {
    let cpu_type_name = value
        .get("cpuType")
        .and_then(|cpu| cpu.get("name"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let supported_device_families = value
        .get("supportedDeviceFamilies")
        .and_then(Value::as_array)
        .map(|families| families.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    HardwareProperties {
        udid: optional_string(value, "udid"),
        ecid: optional_u64(value, "ecid"),
        platform: optional_string(value, "platform"),
        product_type: optional_string(value, "productType"),
        marketing_name: optional_string(value, "marketingName"),
        hardware_model: optional_string(value, "hardwareModel"),
        serial_number: optional_string(value, "serialNumber"),
        device_type: optional_string(value, "deviceType"),
        cpu_type_name,
        supported_device_families,
    }
}

/// Reads one device record: the `identifier` is mandatory (the tool
/// addresses devices by it); a record without one refuses typed instead
/// of being silently dropped.
fn parse_device_record(value: &Value) -> DeviceResult<CoreDeviceRecord> {
    let identifier = optional_string(value, "identifier").ok_or_else(|| {
        DeviceError::DeviceCtlOutputUnreadable {
            detail: "a device record carries no identifier".to_owned(),
        }
    })?;
    Ok(CoreDeviceRecord {
        identifier,
        visibility_class: optional_string(value, "visibilityClass"),
        connection: value
            .get("connectionProperties")
            .map(parse_connection_properties)
            .unwrap_or_default(),
        properties: value
            .get("deviceProperties")
            .map(parse_device_properties)
            .unwrap_or_default(),
        hardware: value
            .get("hardwareProperties")
            .map(parse_hardware_properties)
            .unwrap_or_default(),
    })
}

/// Parses the recorded `devicectl list devices --json-output` body: the
/// envelope plus the `result.devices` array into typed records.
///
/// # Errors
///
/// [`DeviceError::DeviceCtlOutputUnreadable`] when the envelope or a
/// device record does not read as the documented shape;
/// [`DeviceError::DeviceCtlFailed`] when the envelope's outcome is an
/// error.
pub fn parse_devicectl_list_json(body: &str) -> DeviceResult<DeviceList> {
    let (info, result) = parse_envelope(body)?;
    let devices_json = result
        .as_ref()
        .and_then(|result| result.get("devices"))
        .and_then(Value::as_array)
        .ok_or_else(|| DeviceError::DeviceCtlOutputUnreadable {
            detail: "the result carries no devices array".to_owned(),
        })?;
    let devices = devices_json
        .iter()
        .map(parse_device_record)
        .collect::<DeviceResult<Vec<_>>>()?;
    Ok(DeviceList { info, devices })
}

/// Parses the recorded `devicectl device install app --json-output`
/// body: the envelope plus the first `result.installedApplications`
/// entry.
///
/// # Errors
///
/// [`DeviceError::DeviceCtlOutputUnreadable`] when the envelope or the
/// installed-application entry does not read as the documented shape;
/// [`DeviceError::DeviceCtlFailed`] when the envelope's outcome is an
/// error.
pub fn parse_devicectl_install_json(body: &str) -> DeviceResult<InstallReport> {
    let (info, result) = parse_envelope(body)?;
    let app_json = result
        .as_ref()
        .and_then(|result| result.get("installedApplications"))
        .and_then(Value::as_array)
        .and_then(|apps| apps.first())
        .ok_or_else(|| DeviceError::DeviceCtlOutputUnreadable {
            detail: "the result carries no installedApplications entry".to_owned(),
        })?;
    let bundle_id = optional_string(app_json, "bundleID").ok_or_else(|| {
        DeviceError::DeviceCtlOutputUnreadable {
            detail: "the installed application carries no bundleID".to_owned(),
        }
    })?;
    Ok(InstallReport {
        info,
        installed_app: Some(InstalledApplication {
            bundle_id,
            database_uuid: optional_string(app_json, "databaseUUID"),
            installation_url: optional_string(app_json, "installationURL"),
            launch_services_identifier: optional_string(app_json, "launchServicesIdentifier"),
            database_sequence_number: optional_u64(app_json, "databaseSequenceNumber"),
        }),
    })
}

/// Parses the recorded `devicectl device process launch --json-output`
/// body: the envelope plus the `result.process` entry.
///
/// # Errors
///
/// [`DeviceError::DeviceCtlOutputUnreadable`] when the envelope does
/// not read as the documented shape; [`DeviceError::DeviceCtlFailed`]
/// when the envelope's outcome is an error.
pub fn parse_devicectl_launch_json(body: &str) -> DeviceResult<LaunchReport> {
    let (info, result) = parse_envelope(body)?;
    let process = result
        .as_ref()
        .and_then(|result| result.get("process"))
        .map(|process| LaunchedProcess {
            executable: optional_string(process, "executable"),
            process_identifier: optional_u32(process, "processIdentifier"),
        });
    Ok(LaunchReport { info, process })
}

/// Parses the recorded `devicectl device info details --json-output`
/// body: the envelope plus the result's device record.
///
/// # Errors
///
/// [`DeviceError::DeviceCtlOutputUnreadable`] when the envelope or the
/// record does not read as the documented shape;
/// [`DeviceError::DeviceCtlFailed`] when the envelope's outcome is an
/// error.
pub fn parse_devicectl_info_json(body: &str) -> DeviceResult<InfoReport> {
    let (info, result) = parse_envelope(body)?;
    let device = result.as_ref().map(parse_device_record).transpose()?;
    Ok(InfoReport { info, device })
}

/// Parses the recorded `devicectl device copy to --json-output` body:
/// the envelope only (the copy verb reports success through the
/// outcome).
///
/// # Errors
///
/// [`DeviceError::DeviceCtlOutputUnreadable`] when the envelope does
/// not read; [`DeviceError::DeviceCtlFailed`] when the envelope's
/// outcome is an error.
pub fn parse_devicectl_copy_json(body: &str) -> DeviceResult<CopyReport> {
    let (info, _result) = parse_envelope(body)?;
    Ok(CopyReport { info })
}

/// Renders a parsed device list as the deterministic NDJSON golden: one
/// JSON object per device, sorted by `CoreDevice` identifier, the
/// documented fields in a fixed order. Identical inputs render byte
/// identically every run.
///
/// # Panics
///
/// Never: the render only serializes already-parsed typed values.
#[must_use]
pub fn device_list_ndjson(list: &DeviceList) -> String {
    let mut lines: Vec<String> = Vec::new();
    // The envelope line: the outcome and the tool's own version/UUID
    // when the recorded envelope carried them.
    let mut envelope = serde_json::Map::new();
    envelope.insert(
        "outcome".to_owned(),
        Value::String(list.info.outcome.clone()),
    );
    if let Some(version) = &list.info.tool_version {
        envelope.insert("toolVersion".to_owned(), Value::String(version.clone()));
    }
    if let Some(uuid) = &list.info.tool_uuid {
        envelope.insert("toolUUID".to_owned(), Value::String(uuid.clone()));
    }
    lines.push(Value::Object(envelope).to_string());
    // One line per device, sorted by identifier.
    let mut devices = list.devices.clone();
    devices.sort_by(|a, b| a.identifier.cmp(&b.identifier));
    for device in devices {
        let mut object = serde_json::Map::new();
        object.insert(
            "identifier".to_owned(),
            Value::String(device.identifier.clone()),
        );
        for (key, value) in [
            ("visibilityClass", &device.visibility_class),
            ("pairingState", &device.connection.pairing_state),
            ("transportType", &device.connection.transport_type),
            ("tunnelState", &device.connection.tunnel_state),
            ("name", &device.properties.name),
            ("bootState", &device.properties.boot_state),
            (
                "developerModeStatus",
                &device.properties.developer_mode_status,
            ),
            ("osVersionNumber", &device.properties.os_version_number),
            ("udid", &device.hardware.udid),
            ("platform", &device.hardware.platform),
            ("productType", &device.hardware.product_type),
            ("marketingName", &device.hardware.marketing_name),
            ("cpuType", &device.hardware.cpu_type_name),
        ] {
            if let Some(text) = value {
                object.insert(key.to_owned(), Value::String(text.clone()));
            }
        }
        if let Some(ecid) = device.hardware.ecid {
            object.insert("ecid".to_owned(), Value::from(ecid));
        }
        if let Some(ddi) = device.properties.ddi_services_available {
            object.insert("ddiServicesAvailable".to_owned(), Value::from(ddi));
        }
        lines.push(Value::Object(object).to_string());
    }
    let mut rendered = lines.join("\n");
    rendered.push('\n');
    rendered
}

/// The temporary output path a verb writes its `--json-output` file to
/// (a caller-supplied directory + tag; never cached or keyed — the
/// §C.3 rule bans wall-clock/absolute paths in *keyed* artifacts, and
/// this is a transient tool I/O file).
///
/// # Panics
///
/// Never: the join only appends a file name.
#[must_use]
pub fn temp_output_path(dir: &Path, tag: &str) -> PathBuf {
    dir.join(format!("devicectl-{tag}.json"))
}

#[cfg(test)]
mod tests {
    use super::{DEVICECTL_ARGV0, DevicectlBackend, device_list_ndjson, parse_devicectl_list_json};
    use crate::error::DeviceError;
    use hbr_diag::Diagnostic;
    use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
    use std::path::Path;

    /// The recorded list fixture (the golden test replays the same
    /// body).
    const DEVICES: &str = include_str!("../../../fixtures/device/devicectl-devices.json");

    /// An argv-journal driver: records the planned argv, writes a body
    /// to the `--json-output` path, and fails with the configured exit.
    struct JournalDriver {
        argv: std::sync::Mutex<Vec<String>>,
        body: &'static str,
        exit: i32,
    }

    impl ToolDriver for JournalDriver {
        fn run(&self, request: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            self.argv
                .lock()
                .expect("the journal never poisons")
                .push(request.argv.join(" "));
            if self.exit == 0
                && let Some(index) = request.argv.iter().position(|a| *a == "--json-output")
                && let Some(path) = request.argv.get(index + 1)
            {
                std::fs::write(path, self.body).expect("the fake writes its body");
            }
            Ok(ToolResponse {
                exit: self.exit,
                signal: None,
                stdout: Vec::new(),
                stderr: Vec::new(),
                dur: std::time::Duration::ZERO,
                stdout_spill: None,
                stderr_spill: None,
            })
        }
    }

    #[test]
    fn the_info_and_copy_verbs_plan_the_documented_argv() {
        let dir = std::env::temp_dir().join("hbr-devicectl-unit");
        std::fs::create_dir_all(&dir).expect("the temp dir creates");
        let out = dir.join("info-copy.json");
        let driver = JournalDriver {
            argv: std::sync::Mutex::new(Vec::new()),
            body: r#"{"info": {"outcome": "success"}, "result": {"identifier": "ID-1", "deviceProperties": {"name": "iPhone SE"}}}"#,
            exit: 0,
        };
        let backend = DevicectlBackend::new(&driver);
        let info = backend
            .info_details("00001234-0001234A3C03401E", &out)
            .expect("the info verb runs");
        assert_eq!(
            info.device.as_ref().and_then(|d| d.properties.name.clone()),
            Some("iPhone SE".to_owned())
        );
        let copy = backend
            .copy_to_device(
                "00001234-0001234A3C03401E",
                "com.example.runner",
                Path::new("/tmp/settings.plist"),
                "settings.plist",
                &out,
            )
            .expect("the copy verb runs");
        assert_eq!(copy.info.outcome, "success");
        assert_eq!(
            driver.argv.lock().expect("the journal drains").clone(),
            vec![
                "xcrun devicectl device info details --device 00001234-0001234A3C03401E --json-output <out>"
                    .replace("<out>", &out.display().to_string()),
                "xcrun devicectl device copy to --device 00001234-0001234A3C03401E --domain-type appDataContainer --domain-identifier com.example.runner --source /tmp/settings.plist --destination settings.plist --json-output <out>"
                    .replace("<out>", &out.display().to_string()),
            ]
        );
    }

    #[test]
    fn the_golden_render_is_byte_identical_across_runs() {
        let list = parse_devicectl_list_json(DEVICES).expect("the list parses");
        let first = device_list_ndjson(&list);
        let second = device_list_ndjson(&list);
        assert_eq!(first, second, "identical inputs render identically");
        assert_eq!(
            first.lines().count(),
            3,
            "the envelope line plus two device lines"
        );
    }

    #[test]
    fn the_argv0_is_xcrun() {
        assert_eq!(DEVICECTL_ARGV0, "xcrun");
    }

    #[test]
    fn a_spawn_failure_maps_to_the_delegation_refusal() {
        struct RefusingDriver;
        impl ToolDriver for RefusingDriver {
            fn run(&self, _request: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
                Err(Diagnostic::new(
                    hbr_diag::Code::new(710),
                    "the devicectl binary is not on this host".to_owned(),
                    "run on a macOS host".to_owned(),
                ))
            }
        }
        let backend = DevicectlBackend::new(RefusingDriver);
        let err = backend
            .list_devices(Path::new("/tmp/unused.json"))
            .expect_err("the spawn refusal maps typed");
        assert!(matches!(err, DeviceError::DeviceCtlUnavailable { .. }));
        assert_eq!(err.diagnostic().code().raw(), 1613);
    }
}
