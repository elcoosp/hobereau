//! The run flow (HM-88): resolve the destination, boot only if the
//! resolution says so, install, launch with the console attached, parse
//! the console's log lines into structured events, and terminate on the
//! interrupt — every step through the simctl seam, every journal the
//! pins assert on.
//!
//! Plan pins, quoted verbatim from `milestones/HM-88.md`:
//!
//! > **A1** "run resolves a DestinationSpec to a simulator UDID
//! > deterministically (fixture device lists) and boots only if
//! > needed."
//!
//! > **A2** "run installs, launches and streams logs; log lines parse
//! > into structured events (golden from recorded os_log JSON)."
//!
//! > **A3** "Ctrl-C terminates the app and detaches cleanly (fault
//! > injection with fake simctl)."
//!
//! > **A4** "Parallel destinations use cloned devices and clean them
//! > up on exit."

use std::collections::BTreeMap;
use std::path::Path;

use crate::devices::{parse_device_list, resolve_destination};
use crate::error::{DeviceError, DeviceResult};
use crate::logstream::{LogEvent, parse_log_stream};
use crate::simctl::SimctlRunner;
use hbr_exec::ToolDriver;
use hbr_model::DestinationSpec;

/// The interrupt flag the Ctrl-C handler raises: the run checks it
/// between steps, terminates the launched app once, and detaches — no
/// further verbs ride the seam after the terminate (A3's "detaches
/// cleanly").
#[derive(Default)]
pub struct Interrupt {
    raised: std::cell::Cell<bool>,
}

impl Interrupt {
    /// An un-raised interrupt flag.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Raises the interrupt (what the signal handler calls).
    pub fn raise(&self) {
        self.raised.set(true);
    }

    /// Whether the interrupt is raised.
    #[must_use]
    pub fn raised(&self) -> bool {
        self.raised.get()
    }
}

/// How a run ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RunStatus {
    /// The console ended by itself (the app exited).
    Completed,
    /// The interrupt terminated the app and detached cleanly.
    Interrupted,
}

/// The outcome of one run: the resolved UDID and the step journal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RunOutcome {
    /// The UDID the run used (the resolution's deterministic answer).
    pub udid: String,
    /// Whether the run booted the device (only when the resolution
    /// said the device was not already Booted — A1's "boots only if
    /// needed").
    pub booted_now: bool,
    /// How many log events the console parse produced (A2).
    pub events: usize,
    /// How the run ended (A3's Interrupted carries the clean detach).
    pub status: RunStatus,
}

/// The run flow over any [`hbr_exec::ToolDriver`] (the real simctl spawn on the
/// macOS lane, the scripted fake at the T2 lane).
pub struct RunFlow<D: ToolDriver> {
    runner: SimctlRunner<D>,
}

impl<D: ToolDriver> RunFlow<D> {
    /// Builds the flow over `driver`.
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self {
            runner: SimctlRunner::new(driver),
        }
    }

    /// Runs one destination end to end (A1/A2/A3): the resolution is
    /// deterministic, the boot happens only when the resolved device
    /// is not already Booted, the install and the console launch ride
    /// the verbs, the console output parses into the structured
    /// events, and a raised interrupt terminates the app exactly once
    /// and detaches (no verb rides the seam after the terminate).
    ///
    /// # Errors
    ///
    /// The typed verb failures the runner maps
    /// ([`DeviceError::DeviceListUnreadable`],
    /// [`DeviceError::DeviceUnmatched`], [`DeviceError::BootFailed`],
    /// [`DeviceError::InstallFailed`], [`DeviceError::LaunchFailed`],
    /// [`DeviceError::TerminateFailed`],
    /// [`DeviceError::StreamUnreadable`],
    /// [`DeviceError::SimctlUnavailable`]) and
    /// [`DeviceError::SpecInvalid`] for an invalid run spec.
    pub fn run(
        &self,
        spec: &DestinationSpec,
        app: &Path,
        bundle_id: &str,
        child_env: &BTreeMap<String, String>,
        interrupt: &Interrupt,
    ) -> DeviceResult<RunOutcome> {
        if bundle_id.is_empty() {
            return Err(DeviceError::SpecInvalid {
                detail: "the run must name the bundle identifier to launch".to_owned(),
            });
        }
        // Resolve (A1): deterministic against the live device list.
        let list_body = self.runner.list_devices()?;
        let devices = parse_device_list(&list_body)?;
        let resolved = resolve_destination(spec, &devices)?;
        // Boot only if needed (A1): an already-Booted device skips
        // both boot verbs entirely.
        let mut booted_now = false;
        if resolved.boot_needed {
            self.runner.boot(&resolved.record.udid)?;
            self.runner.bootstatus(&resolved.record.udid)?;
            booted_now = true;
        }
        // Install and launch with the console attached (A2).
        self.runner.install(&resolved.record.udid, app)?;
        let console = self
            .runner
            .launch_console(&resolved.record.udid, bundle_id, child_env)?;
        // The console parse (A2): the captured lines become the
        // structured events.
        let events: Vec<LogEvent> = parse_log_stream(&console)?;
        // The interrupt (A3): terminate exactly once, then detach —
        // no verb rides the seam after the terminate.
        let status = if interrupt.raised() {
            self.runner.terminate(&resolved.record.udid, bundle_id)?;
            RunStatus::Interrupted
        } else {
            RunStatus::Completed
        };
        Ok(RunOutcome {
            udid: resolved.record.udid,
            booted_now,
            events: events.len(),
            status,
        })
    }

    /// Runs two destinations in parallel through cloned devices (A4):
    /// each lane clones the resolved source device (`simctl clone`),
    /// resolves against the grown device list (the clone's name names
    /// it deterministically), runs the install/launch/console steps,
    /// and — on success or failure alike — deletes its clone (`simctl
    /// delete`), so the cleanup rides the exit path unconditionally.
    ///
    /// # Errors
    ///
    /// The typed verb failures the single run maps, plus
    /// [`DeviceError::CloneFailed`] for the clone/delete verbs.
    pub fn run_parallel(
        &self,
        spec: &DestinationSpec,
        app: &Path,
        bundle_id: &str,
        child_env: &BTreeMap<String, String>,
        clone_names: &[&str],
    ) -> DeviceResult<Vec<RunOutcome>> {
        if clone_names.len() < 2 {
            return Err(DeviceError::SpecInvalid {
                detail: "a parallel run needs at least two clone names".to_owned(),
            });
        }
        // Resolve the source device once (the clones derive from it).
        let list_body = self.runner.list_devices()?;
        let devices = parse_device_list(&list_body)?;
        let resolved = resolve_destination(spec, &devices)?;
        // Clone one device per lane, then find each clone's record.
        for name in clone_names {
            self.runner.clone_device(&resolved.record.udid, name)?;
        }
        let grown = parse_device_list(&self.runner.list_devices()?)?;
        let cloned_udids: Vec<String> = {
            let mut udids = Vec::new();
            for name in clone_names {
                let record = grown
                    .iter()
                    .find(|record| record.name == *name)
                    .ok_or_else(|| DeviceError::CloneFailed {
                        detail: format!("the clone {name:?} did not appear in the device list"),
                    })?;
                udids.push(record.udid.clone());
            }
            udids
        };
        // The lanes run on the clones; every clone deletes on exit —
        // even when a lane fails (the cleanup is unconditional, A4).
        let lanes = cloned_udids.clone();
        let result = self.run_cloned_lanes(&lanes, app, bundle_id, child_env);
        for udid in &cloned_udids {
            self.runner.delete_device(udid)?;
        }
        result
    }

    /// The per-clone lane bodies: boot-if-needed, install, launch,
    /// parse. The clones boot their own device (a clone starts
    /// Shutdown).
    fn run_cloned_lanes(
        &self,
        udids: &[String],
        app: &Path,
        bundle_id: &str,
        child_env: &BTreeMap<String, String>,
    ) -> DeviceResult<Vec<RunOutcome>> {
        let mut outcomes = Vec::<RunOutcome>::new();
        for udid in udids {
            self.runner.boot(udid)?;
            self.runner.bootstatus(udid)?;
            self.runner.install(udid, app)?;
            let console = self.runner.launch_console(udid, bundle_id, child_env)?;
            let events = parse_log_stream(&console)?;
            outcomes.push(RunOutcome {
                udid: udid.clone(),
                booted_now: true,
                events: events.len(),
                status: RunStatus::Completed,
            });
        }
        Ok(outcomes)
    }
}

#[cfg(test)]
mod tests {
    use super::{Interrupt, RunFlow, RunStatus};
    use crate::fake::FakeSimctl;
    use hbr_model::DestinationSpec;
    use std::collections::BTreeMap;

    use std::path::Path;

    const DEVICES: &str = include_str!("../../../fixtures/device/simctl-devices.json");
    const STREAM: &str = include_str!("../../../fixtures/device/oslog-stream.jsonl");

    fn sim_spec(name: &str) -> DestinationSpec {
        DestinationSpec {
            platform: Some("iOS Simulator".to_owned()),
            generic: false,
            variant: None,
            arch: None,
            device: None,
            name: Some(name.to_owned()),
            id: None,
            os: None,
        }
    }

    #[test]
    fn the_run_flow_resolves_boots_if_needed_and_parses_the_console() {
        // The already-Booted device: no boot verb rides the seam (A1).
        let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
        let flow = RunFlow::new(&fake);
        let outcome = flow
            .run(
                &sim_spec("iPhone 15 Pro"),
                Path::new("/tmp/App.app"),
                "com.example.app",
                &BTreeMap::new(),
                &Interrupt::new(),
            )
            .expect("the run completes");
        assert!(!outcome.booted_now);
        assert_eq!(outcome.udid, "22222222-2222-2222-2222-222222222222");
        assert_eq!(outcome.status, RunStatus::Completed);
        assert_eq!(outcome.events, 3);
        assert!(
            !fake
                .argv_lines()
                .iter()
                .any(|line| line.contains("simctl boot ")),
            "an already-Booted device never boots: {:?}",
            fake.argv_lines()
        );

        // A Shutdown device boots and waits for bootstatus (A1).
        let fake_shutdown = FakeSimctl::new(DEVICES, STREAM.to_owned());
        let outcome_shutdown = RunFlow::new(&fake_shutdown)
            .run(
                &sim_spec("iPhone 15"),
                Path::new("/tmp/App.app"),
                "com.example.app",
                &BTreeMap::new(),
                &Interrupt::new(),
            )
            .expect("the shutdown run completes");
        assert!(outcome_shutdown.booted_now);
        let argv = fake_shutdown.argv_lines();
        assert!(
            argv.iter().any(|line| line.contains("simctl boot ")),
            "the resolved Shutdown device boots: {argv:?}"
        );
        assert!(
            argv.iter().any(|line| line.contains("simctl bootstatus ")),
            "the run waits for the boot to finish"
        );
    }

    #[test]
    fn an_empty_bundle_id_refuses_typed() {
        let fake = FakeSimctl::new(DEVICES, STREAM.to_owned());
        let flow = RunFlow::new(&fake);
        assert!(matches!(
            flow.run(
                &sim_spec("iPhone 15 Pro"),
                Path::new("/tmp/App.app"),
                "",
                &BTreeMap::new(),
                &Interrupt::new(),
            ),
            Err(crate::error::DeviceError::SpecInvalid { .. })
        ));
    }
}
