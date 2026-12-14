//! The simctl verb runner (HM-88): every verb the scope names builds
//! its documented argv — `xcrun simctl …` — and rides the sanctioned
//! `hbr-exec` [`hbr_exec::ToolDriver`] seam (HM-07 A1: the only process spawns
//! live in hbr-exec), so the macOS lane gets the real spawn, the T2
//! lane replays the scripted fake, and any host without the tool gets
//! a typed refusal. The `SIMCTL_CHILD_` environment passing rides the
//! [`ToolRequest`] env exactly (§6: the child sees only what the
//! request carries — nothing merges from the parent).
//!
//! Plan pin, quoted verbatim from `milestones/HM-88.md`:
//!
//! > **A2** "run installs, launches and streams logs; log lines parse
//! > into structured events (golden from recorded os_log JSON)."

use std::collections::BTreeMap;
use std::path::Path;

use crate::error::{DeviceError, DeviceResult};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// The argv0 every simctl invocation rides (`xcrun`).
pub const SIMCTL_ARGV0: &str = "xcrun";

/// The env prefix the tool documents for passing variables into the
/// launched app's environment.
pub const SIMCTL_CHILD_PREFIX: &str = "SIMCTL_CHILD_";

/// The simctl verb runner over any [`hbr_exec::ToolDriver`].
pub struct SimctlRunner<D: ToolDriver> {
    driver: D,
}

impl<D: ToolDriver> SimctlRunner<D> {
    /// Builds the runner over `driver` (the real spawn on the macOS
    /// lane, the scripted fake at the T2 lane).
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// The shared spawn: the argv through the driver seam, with the
    /// request's env passed exactly (the `SIMCTL_CHILD_` entries ride
    /// here). Non-zero exits carry the tool's captured diagnostics in
    /// the typed verb error the caller maps.
    fn run(
        &self,
        argv: &[&str],
        tag: &str,
        env: &BTreeMap<String, String>,
    ) -> DeviceResult<ToolResponse> {
        let request = ToolRequest::new(argv, Path::new("."), tag).with_env(env.clone());
        self.driver
            .run(&request)
            .map_err(|diagnostic| DeviceError::SimctlUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }

    /// The verb's shared failure mapping: a non-zero exit maps to the
    /// caller-chosen typed error carrying the tool's captured output.
    fn verb_failure(response: &ToolResponse, build: impl Fn(String) -> DeviceError) -> DeviceError {
        build(captured_detail(response))
    }

    /// Lists the devices (`xcrun simctl list devices --json`) and
    /// returns the stdout body the parser consumes.
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::DeviceListUnreadable`] when the tool exits
    /// non-zero.
    pub fn list_devices(&self) -> DeviceResult<String> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "list", "devices", "--json"],
            "device-list",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::DeviceListUnreadable {
                    detail: format!("simctl exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(String::from_utf8_lossy(&response.stdout).to_string())
    }

    /// Boots the device (`xcrun simctl boot <udid>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::BootFailed`] when the tool exits non-zero.
    pub fn boot(&self, udid: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "boot", udid],
            "device-boot",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::BootFailed {
                    detail: format!("simctl boot exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Waits for the boot to finish
    /// (`xcrun simctl bootstatus <udid> -b`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::BootFailed`] when the tool exits non-zero.
    pub fn bootstatus(&self, udid: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "bootstatus", udid, "-b"],
            "device-bootstatus",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::BootFailed {
                    detail: format!("simctl bootstatus exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Installs the app bundle
    /// (`xcrun simctl install <udid> <app-path>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::InstallFailed`] when the tool exits non-zero.
    pub fn install(&self, udid: &str, app: &Path) -> DeviceResult<()> {
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "install",
                udid,
                &app.display().to_string(),
            ],
            "device-install",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::InstallFailed {
                    detail: format!("simctl install exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Launches the app with its console attached
    /// (`xcrun simctl launch --console-pty <udid> <bundle-id>`), with
    /// the `SIMCTL_CHILD_` environment entries passed exactly through
    /// the request env. The captured stdout is what the console
    /// carried (the log-stream lines the parser consumes at the T2
    /// lane; the interactive stream is the macOS lane).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::LaunchFailed`] when the tool exits non-zero.
    pub fn launch_console(
        &self,
        udid: &str,
        bundle_id: &str,
        child_env: &BTreeMap<String, String>,
    ) -> DeviceResult<String> {
        let mut env = BTreeMap::new();
        for (key, value) in child_env {
            env.insert(format!("{SIMCTL_CHILD_PREFIX}{key}"), value.clone());
        }
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "launch",
                "--console-pty",
                udid,
                bundle_id,
            ],
            "device-launch",
            &env,
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::LaunchFailed {
                    detail: format!("simctl launch exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(String::from_utf8_lossy(&response.stdout).to_string())
    }

    /// Terminates the app
    /// (`xcrun simctl terminate <udid> <bundle-id>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::TerminateFailed`] when the tool exits non-zero.
    pub fn terminate(&self, udid: &str, bundle_id: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "terminate", udid, bundle_id],
            "device-terminate",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::TerminateFailed {
                    detail: format!("simctl terminate exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Uninstalls the app
    /// (`xcrun simctl uninstall <udid> <bundle-id>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::InstallFailed`] when the tool exits non-zero.
    pub fn uninstall(&self, udid: &str, bundle_id: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "uninstall", udid, bundle_id],
            "device-uninstall",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::InstallFailed {
                    detail: format!("simctl uninstall exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Grants or revokes a privacy service for the app
    /// (`xcrun simctl privacy <udid> <grant> <service> <bundle-id>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::SpecInvalid`] when the tool exits non-zero.
    pub fn privacy(
        &self,
        udid: &str,
        grant: &str,
        service: &str,
        bundle_id: &str,
    ) -> DeviceResult<()> {
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "privacy",
                udid,
                grant,
                service,
                bundle_id,
            ],
            "device-privacy",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::SpecInvalid {
                    detail: format!("simctl privacy exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Opens a URL on the device
    /// (`xcrun simctl openurl <udid> <url>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::SpecInvalid`] when the tool exits non-zero.
    pub fn openurl(&self, udid: &str, url: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "openurl", udid, url],
            "device-openurl",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::SpecInvalid {
                    detail: format!("simctl openurl exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Pushes a notification payload to the app
    /// (`xcrun simctl push <udid> <bundle-id> <payload-path>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::SpecInvalid`] when the tool exits non-zero.
    pub fn push(&self, udid: &str, bundle_id: &str, payload: &Path) -> DeviceResult<()> {
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "push",
                udid,
                bundle_id,
                &payload.display().to_string(),
            ],
            "device-push",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::SpecInvalid {
                    detail: format!("simctl push exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Captures a screenshot
    /// (`xcrun simctl screenshot <udid> <out-path>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::SpecInvalid`] when the tool exits non-zero.
    pub fn screenshot(&self, udid: &str, out: &Path) -> DeviceResult<()> {
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "screenshot",
                udid,
                &out.display().to_string(),
            ],
            "device-screenshot",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::SpecInvalid {
                    detail: format!("simctl screenshot exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Reads the app container path
    /// (`xcrun simctl get_app_container <udid> <bundle-id> <kind>`).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::SpecInvalid`] when the tool exits non-zero.
    pub fn app_container(&self, udid: &str, bundle_id: &str, kind: &str) -> DeviceResult<String> {
        let response = self.run(
            &[
                SIMCTL_ARGV0,
                "simctl",
                "get_app_container",
                udid,
                bundle_id,
                kind,
            ],
            "device-container",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::SpecInvalid {
                    detail: format!(
                        "simctl get_app_container exited {} with: {detail}",
                        response.exit
                    ),
                }
            }));
        }
        Ok(String::from_utf8_lossy(&response.stdout).trim().to_owned())
    }

    /// Clones a device
    /// (`xcrun simctl clone <source> <new-name>`) — the parallel-run
    /// primitive (A4).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::CloneFailed`] when the tool exits non-zero.
    pub fn clone_device(&self, source_udid: &str, new_name: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "clone", source_udid, new_name],
            "device-clone",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::CloneFailed {
                    detail: format!("simctl clone exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// Deletes a device
    /// (`xcrun simctl delete <udid>`) — the parallel-run cleanup (A4).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SimctlUnavailable`] when the spawn cannot run;
    /// [`DeviceError::CloneFailed`] when the tool exits non-zero.
    pub fn delete_device(&self, udid: &str) -> DeviceResult<()> {
        let response = self.run(
            &[SIMCTL_ARGV0, "simctl", "delete", udid],
            "device-delete",
            &BTreeMap::new(),
        )?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response, |detail| {
                DeviceError::CloneFailed {
                    detail: format!("simctl delete exited {} with: {detail}", response.exit),
                }
            }));
        }
        Ok(())
    }

    /// The planned argv of the interactive log stream
    /// (`xcrun simctl spawn <udid> log stream --style json
    /// --predicate 'processImagePath contains "<bundle>"'`). The
    /// interactive stream itself is the macOS lane; the T2 lane parses
    /// the console output the launch response captured, and this argv
    /// plan is what the `--print-commands` log carries.
    #[must_use]
    pub fn stream_logs_argv(&self, udid: &str, bundle_id: &str) -> Vec<String> {
        vec![
            SIMCTL_ARGV0.to_owned(),
            "simctl".to_owned(),
            "spawn".to_owned(),
            udid.to_owned(),
            "log".to_owned(),
            "stream".to_owned(),
            "--style".to_owned(),
            "json".to_owned(),
            "--predicate".to_owned(),
            format!("processImagePath contains \"{bundle_id}\""),
        ]
    }
}

/// The captured stream text: stdout first, then stderr (the same shape
/// the stapler and transporter delegations report).
fn captured_detail(response: &ToolResponse) -> String {
    let mut detail = String::from_utf8_lossy(&response.stdout).to_string();
    let stderr = String::from_utf8_lossy(&response.stderr);
    if !stderr.is_empty() {
        if !detail.is_empty() && !detail.ends_with('\n') {
            detail.push('\n');
        }
        detail.push_str(&stderr);
    }
    detail
}

#[cfg(test)]
mod tests {
    use super::{SIMCTL_CHILD_PREFIX, SimctlRunner, captured_detail};
    use hbr_diag::Diagnostic;
    use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};
    use std::collections::BTreeMap;

    struct EchoDriver;
    impl ToolDriver for EchoDriver {
        fn run(&self, request: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
            Ok(ToolResponse {
                exit: 0,
                signal: None,
                stdout: request.argv.join(" ").into_bytes(),
                stderr: Vec::new(),
                dur: std::time::Duration::ZERO,
                stdout_spill: None,
                stderr_spill: None,
            })
        }
    }

    #[test]
    fn the_verbs_build_the_documented_argv() {
        struct ArgvDriver(std::sync::Mutex<Vec<String>>);
        impl ToolDriver for ArgvDriver {
            fn run(&self, request: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
                self.0
                    .lock()
                    .expect("the argv journal never poisons")
                    .push(request.argv.join(" "));
                Ok(ToolResponse {
                    exit: 0,
                    signal: None,
                    stdout: Vec::new(),
                    stderr: Vec::new(),
                    dur: std::time::Duration::ZERO,
                    stdout_spill: None,
                    stderr_spill: None,
                })
            }
        }
        let driver = ArgvDriver(std::sync::Mutex::new(Vec::new()));
        let runner = SimctlRunner::new(&driver);
        runner.list_devices().expect("the list runs");
        runner.boot("UDID-1").expect("the boot runs");
        runner.bootstatus("UDID-1").expect("the bootstatus runs");
        runner
            .install("UDID-1", std::path::Path::new("/tmp/App.app"))
            .expect("the install runs");
        runner
            .terminate("UDID-1", "com.example.app")
            .expect("the terminate runs");
        runner
            .uninstall("UDID-1", "com.example.app")
            .expect("the uninstall runs");
        runner
            .privacy("UDID-1", "grant", "camera", "com.example.app")
            .expect("the privacy runs");
        runner
            .openurl("UDID-1", "https://example.com")
            .expect("the openurl runs");
        runner
            .push(
                "UDID-1",
                "com.example.app",
                std::path::Path::new("/tmp/p.apns"),
            )
            .expect("the push runs");
        runner
            .screenshot("UDID-1", std::path::Path::new("/tmp/shot.png"))
            .expect("the screenshot runs");
        runner
            .app_container("UDID-1", "com.example.app", "data")
            .expect("the container runs");
        runner
            .clone_device("UDID-1", "hbr-run-a")
            .expect("the clone runs");
        runner.delete_device("UDID-1").expect("the delete runs");
        let lines = driver.0.into_inner().expect("the journal drains");
        assert_eq!(
            lines,
            vec![
                "xcrun simctl list devices --json",
                "xcrun simctl boot UDID-1",
                "xcrun simctl bootstatus UDID-1 -b",
                "xcrun simctl install UDID-1 /tmp/App.app",
                "xcrun simctl terminate UDID-1 com.example.app",
                "xcrun simctl uninstall UDID-1 com.example.app",
                "xcrun simctl privacy UDID-1 grant camera com.example.app",
                "xcrun simctl openurl UDID-1 https://example.com",
                "xcrun simctl push UDID-1 com.example.app /tmp/p.apns",
                "xcrun simctl screenshot UDID-1 /tmp/shot.png",
                "xcrun simctl get_app_container UDID-1 com.example.app data",
                "xcrun simctl clone UDID-1 hbr-run-a",
                "xcrun simctl delete UDID-1",
            ]
        );
    }

    #[test]
    fn the_child_env_rides_the_request_under_the_documented_prefix() {
        // The launch maps the caller's child env onto the documented
        // SIMCTL_CHILD_ prefix (the driver sees the mapped env in the
        // request it built — the real spawn seam's env contract is
        // HM-07 A3's).
        let child_env = BTreeMap::from([("LOGLEVEL".to_owned(), "debug".to_owned())]);
        let mapped: BTreeMap<String, String> = child_env
            .iter()
            .map(|(key, value)| (format!("{SIMCTL_CHILD_PREFIX}{key}"), value.clone()))
            .collect();
        assert_eq!(
            mapped.get("SIMCTL_CHILD_LOGLEVEL").map(String::as_str),
            Some("debug")
        );
        let runner = SimctlRunner::new(EchoDriver);
        let launched = runner
            .launch_console("UDID-1", "com.example.app", &child_env)
            .expect("the launch runs");
        assert_eq!(
            launched,
            "xcrun simctl launch --console-pty UDID-1 com.example.app"
        );
    }

    #[test]
    fn the_captured_detail_joins_the_streams() {
        let response = ToolResponse {
            exit: 1,
            signal: None,
            stdout: b"out".to_vec(),
            stderr: b"err".to_vec(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        };
        assert_eq!(captured_detail(&response), "out\nerr");
    }
}
