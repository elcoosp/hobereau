//! The machine-stamp probe (HM-65 A3): hardware benchmark rows record
//! machine, OS, Xcode and toolchain stamps — a number without a machine
//! identity is not a claim.
//!
//! The probe never spawns a process itself: the command runner is
//! injected (`HM-07 A1`: no process spawns outside the `hbr-exec` seam).
//! Production callers pass a runner backed by `hbr-exec`'s `RealDriver`;
//! tests pass fakes.

/// The machine identity recorded on hardware ledger rows (HM-65 A3).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct MachineStamp {
    /// The machine architecture (`uname -m`: `arm64`, `x86_64`).
    pub machine: String,
    /// The operating system (`uname -s`: `Darwin`, `Linux`).
    pub os: String,
    /// The Xcode identity (`xcodebuild -version` first line; `none`
    /// when the host has no Xcode — recorded, never omitted).
    pub xcode: String,
    /// The Rust toolchain identity (`rustc --version`).
    pub toolchain: String,
}

impl MachineStamp {
    /// The stamp value recorded when a probe finds no tool (`none` —
    /// the corpus-ledger convention).
    pub const NONE: &'static str = "none";

    /// Probes the four stamps through the injected runner. Every probe
    /// is recorded: a failed probe records `unknown` (or `none` — the
    /// [`Self::NONE`] corpus convention — for Xcode) rather than
    /// dropping the field.
    #[must_use]
    pub fn probe(runner: &mut dyn FnMut(&[&str]) -> Option<String>) -> Self {
        let machine = runner(&["uname", "-m"]).unwrap_or_else(|| "unknown".to_owned());
        let os = runner(&["uname", "-s"]).unwrap_or_else(|| "unknown".to_owned());
        let xcode = runner(&["xcodebuild", "-version"])
            .and_then(|text| text.lines().next().map(ToOwned::to_owned))
            .unwrap_or_else(|| Self::NONE.to_owned());
        let toolchain = runner(&["rustc", "--version"]).unwrap_or_else(|| "unknown".to_owned());
        Self {
            machine,
            os,
            xcode,
            toolchain,
        }
    }

    /// Every field is recorded (non-empty): the A3 completeness check a
    /// hardware row must pass before it lands in the ledger.
    ///
    /// # Errors
    ///
    /// [`crate::BenchError::StampMissing`] naming the first empty field.
    pub fn check_complete(&self, claim: &str) -> BenchResult<()> {
        for (field, value) in [
            ("machine", &self.machine),
            ("os", &self.os),
            ("xcode", &self.xcode),
            ("toolchain", &self.toolchain),
        ] {
            if value.trim().is_empty() {
                return Err(crate::BenchError::StampMissing {
                    claim: claim.to_owned(),
                    field: field.to_owned(),
                });
            }
        }
        Ok(())
    }
}

use crate::BenchResult;
