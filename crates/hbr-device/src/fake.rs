//! The scripted fake simctl (HM-88's T2 `FakeDriver`): a
//! [`hbr_exec::ToolDriver`] implementation that models the real tool's observable
//! behavior — the device list serializes from in-memory state, `boot`
//! transitions a device to `Booted`, `bootstatus` waits (exit 0 once
//! booted, the fault exit otherwise), the install/launch/terminate
//! verbs record their argv and return the canned console output, the
//! clone/delete verbs mutate the state — with per-verb fault injection
//! (the next call of a verb exits non-zero once) and a deterministic
//! argv journal the pins assert on. Every response is deterministic:
//! no wall clock, no pids, no durations.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use crate::devices::{DeviceRecord, DeviceState};
use hbr_diag::Diagnostic;
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// The scripted fake simctl: in-memory device state + verb journals +
/// fault injection (the mutex keeps the shared-reference pins honest —
/// the `ToolDriver` bound is `Send + Sync`).
pub struct FakeSimctl {
    state: Mutex<FakeState>,
}

struct FakeState {
    devices: Vec<DeviceRecord>,
    booted_seen: BTreeSet<String>,
    clone_names: BTreeSet<String>,
    deleted: Vec<String>,
    argv: Vec<String>,
    faults: BTreeMap<String, (i32, String)>,
    launch_stdout: String,
}

impl FakeSimctl {
    /// Builds the fake from the recorded device list body (the same
    /// fixture the real tool's JSON output would carry).
    ///
    /// # Panics
    ///
    /// Never in practice: the fixture body is a repo constant that the
    /// device-list parser accepts; a malformed fixture panics at
    /// construction (the fake cannot serve an unreadable list).
    #[must_use]
    pub fn new(device_list_body: &str, launch_stdout: String) -> Self {
        let devices = crate::devices::parse_device_list(device_list_body)
            .expect("the recorded device list parses");
        Self {
            state: Mutex::new(FakeState {
                devices,
                booted_seen: BTreeSet::new(),
                clone_names: BTreeSet::new(),
                deleted: Vec::new(),
                argv: Vec::new(),
                faults: BTreeMap::new(),
                launch_stdout,
            }),
        }
    }

    /// Injects one fault: the next call of `verb` exits `exit` with
    /// `detail` on stderr (the A3/A4 fault injection).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    pub fn fail_next(&self, verb: &str, exit: i32, detail: &str) {
        self.state
            .lock()
            .expect("the fake state never poisons")
            .faults
            .insert(verb.to_owned(), (exit, detail.to_owned()));
    }

    /// The argv lines the fake saw, in order (space-joined, the same
    /// rendering the `--print-commands` log carries).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    #[must_use]
    pub fn argv_lines(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("the fake state never poisons")
            .argv
            .clone()
    }

    /// The UDIDs the fake saw deleted, in order (the A4 cleanup
    /// journal).
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    #[must_use]
    pub fn deleted(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("the fake state never poisons")
            .deleted
            .clone()
    }

    /// The clone names the fake saw created, in order.
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    #[must_use]
    pub fn cloned(&self) -> Vec<String> {
        self.state
            .lock()
            .expect("the fake state never poisons")
            .clone_names
            .iter()
            .cloned()
            .collect()
    }

    /// The device list serialized from the fake's current state (the
    /// deterministic envelope shape the real tool emits, runtime keys
    /// sorted) — the pins assert on the post-run state.
    ///
    /// # Panics
    ///
    /// Panics when the fake's state mutex is poisoned (never in
    /// practice: no closure panics while holding the lock).
    #[must_use]
    pub fn devices_json(&self) -> String {
        let state = self.state.lock().expect("the fake state never poisons");
        serialize_devices(&state.devices)
    }
}

/// Serializes the device records into the deterministic envelope shape
/// (runtime keys sorted, records in state order).
fn serialize_devices(devices: &[DeviceRecord]) -> String {
    let mut runtimes: BTreeMap<&str, Vec<&DeviceRecord>> = BTreeMap::new();
    for record in devices {
        runtimes
            .entry(record.runtime.as_str())
            .or_default()
            .push(record);
    }
    let envelope = serde_json::json!({
        "devices": runtimes.iter().map(|(runtime, records)| {
            (
                (*runtime).to_owned(),
                records.iter().map(|record| serde_json::json!({
                    "udid": record.udid,
                    "name": record.name,
                    "state": record.state.as_str(),
                    "isAvailable": record.is_available,
                    "deviceTypeIdentifier": record.device_type,
                })).collect::<Vec<_>>(),
            )
        }).collect::<BTreeMap<_, _>>(),
    });
    envelope.to_string()
}

/// The shared exit-0 response (empty streams, no duration).
fn success_response() -> ToolResponse {
    ToolResponse {
        exit: 0,
        signal: None,
        stdout: Vec::new(),
        stderr: Vec::new(),
        dur: std::time::Duration::ZERO,
        stdout_spill: None,
        stderr_spill: None,
    }
}

impl ToolDriver for FakeSimctl {
    fn run(&self, request: &ToolRequest) -> Result<ToolResponse, Diagnostic> {
        let argv: Vec<String> = request.argv.iter().map(String::from).collect();
        // The verb key: the first token after `simctl` (the tool's own
        // verb).
        let verb = argv
            .iter()
            .position(|token| token == "simctl")
            .and_then(|index| argv.get(index + 1).cloned())
            .unwrap_or_default();
        let mut state = self.state.lock().expect("the fake state never poisons");
        state.argv.push(argv.join(" "));
        if let Some((exit, detail)) = state.faults.remove(&verb) {
            return Ok(ToolResponse {
                exit,
                signal: None,
                stdout: Vec::new(),
                stderr: detail.into_bytes(),
                dur: std::time::Duration::ZERO,
                stdout_spill: None,
                stderr_spill: None,
            });
        }
        match verb.as_str() {
            "list" => {
                let body = serialize_devices(&state.devices);
                Ok(ToolResponse {
                    exit: 0,
                    signal: None,
                    stdout: body.into_bytes(),
                    stderr: Vec::new(),
                    dur: std::time::Duration::ZERO,
                    stdout_spill: None,
                    stderr_spill: None,
                })
            }
            "boot" => {
                let target = argv.get(3).cloned().unwrap_or_default();
                if let Some(record) = state
                    .devices
                    .iter_mut()
                    .find(|record| record.udid == target)
                {
                    record.state = DeviceState::Booted;
                    state.booted_seen.insert(target);
                }
                Ok(success_response())
            }
            "bootstatus" => {
                let udid = argv.get(3).cloned().unwrap_or_default();
                let booted = state
                    .devices
                    .iter()
                    .any(|record| record.udid == udid && record.state == DeviceState::Booted);
                if booted {
                    Ok(success_response())
                } else {
                    Ok(ToolResponse {
                        exit: 70,
                        signal: None,
                        stdout: Vec::new(),
                        stderr: b"Device failed to boot".to_vec(),
                        dur: std::time::Duration::ZERO,
                        stdout_spill: None,
                        stderr_spill: None,
                    })
                }
            }
            "launch" => Ok(ToolResponse {
                exit: 0,
                signal: None,
                stdout: state.launch_stdout.clone().into_bytes(),
                stderr: Vec::new(),
                dur: std::time::Duration::ZERO,
                stdout_spill: None,
                stderr_spill: None,
            }),
            "clone" => {
                let source = argv.get(3).cloned().unwrap_or_default();
                let name = argv.get(4).cloned().unwrap_or_default();
                let derived = state
                    .devices
                    .iter()
                    .find(|record| record.udid == source)
                    .map(|record| (record.runtime.clone(), record.device_type.clone()));
                if let Some((runtime, device_type)) = derived {
                    let udid = format!("clone-{}-{}", source, state.clone_names.len() + 1);
                    state.devices.push(DeviceRecord {
                        udid,
                        name: name.clone(),
                        state: DeviceState::Shutdown,
                        runtime,
                        device_type,
                        is_available: true,
                    });
                    state.clone_names.insert(name);
                }
                Ok(success_response())
            }
            "delete" => {
                if let Some(udid) = argv.get(3).cloned() {
                    state.devices.retain(|record| record.udid != udid);
                    state.booted_seen.remove(&udid);
                    state.deleted.push(udid);
                }
                Ok(success_response())
            }
            _ => Ok(success_response()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FakeSimctl;
    use crate::devices::{DeviceState, parse_device_list};
    use hbr_exec::{ToolDriver, ToolRequest};

    const DEVICES: &str = include_str!("../../../fixtures/device/simctl-devices.json");

    #[test]
    fn the_boot_transition_moves_the_state_and_the_list_reflects_it() {
        let fake = FakeSimctl::new(DEVICES, String::new());
        let request = ToolRequest::new(
            &[
                "xcrun",
                "simctl",
                "boot",
                "11111111-1111-1111-1111-111111111111",
            ],
            ".",
            "device-boot",
        );
        let response = fake.run(&request).expect("the boot runs");
        assert_eq!(response.exit, 0);
        let records = parse_device_list(&fake.devices_json()).expect("the state parses");
        let booted = records
            .iter()
            .find(|record| record.udid == "11111111-1111-1111-1111-111111111111")
            .expect("the device persists");
        assert_eq!(booted.state, DeviceState::Booted);
        assert!(fake.argv_lines()[0].contains("simctl boot"));
    }

    #[test]
    fn the_fault_injection_fails_the_verb_once_and_journals_it() {
        let fake = FakeSimctl::new(DEVICES, String::new());
        fake.fail_next("clone", 73, "the clone failed");
        let request = ToolRequest::new(
            &[
                "xcrun",
                "simctl",
                "clone",
                "11111111-1111-1111-1111-111111111111",
                "hbr-x",
            ],
            ".",
            "device-clone",
        );
        let failed = fake.run(&request).expect("the fake returns the fault");
        assert_eq!(failed.exit, 73);
        assert_eq!(String::from_utf8_lossy(&failed.stderr), "the clone failed");
        // The retry succeeds (the fault is once).
        let retried = fake.run(&request).expect("the retry succeeds");
        assert_eq!(retried.exit, 0);
        assert_eq!(fake.cloned(), vec!["hbr-x"]);
    }

    #[test]
    fn the_delete_journals_the_cleanup_in_order() {
        let fake = FakeSimctl::new(DEVICES, String::new());
        let first = ToolRequest::new(
            &[
                "xcrun",
                "simctl",
                "delete",
                "11111111-1111-1111-1111-111111111111",
            ],
            ".",
            "device-delete",
        );
        let second = ToolRequest::new(
            &[
                "xcrun",
                "simctl",
                "delete",
                "22222222-2222-2222-2222-222222222222",
            ],
            ".",
            "device-delete",
        );
        fake.run(&first).expect("the first delete runs");
        fake.run(&second).expect("the second delete runs");
        assert_eq!(fake.deleted().len(), 2);
        let records = parse_device_list(&fake.devices_json()).expect("the state parses");
        assert_eq!(
            records
                .iter()
                .map(|record| record.udid.as_str())
                .collect::<Vec<_>>(),
            vec!["33333333-3333-3333-3333-333333333333"],
            "exactly the deleted devices leave the state"
        );
    }
}
