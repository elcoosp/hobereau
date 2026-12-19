//! The stapler delegation seam (HM-85 A4): the macOS half of the
//! notarization flow rides Apple's own `xcrun stapler` — stapling
//! embeds the ticket and `stapler validate` checks the result — driven
//! through the repo's sanctioned `hbr-exec` driver seam (HM-07 A1: the
//! only process spawns live in `crates/hbr-exec`), so the macOS lane
//! gets the real spawn and any other host gets a typed refusal instead
//! of a fake success. The ticket's contents ride the notarization log's
//! `ticketContents` entries ([`crate::notary_log::NotaryTicketEntry`]);
//! the ticket's embedding location inside the code signature is the
//! T3 spike (the milestone: "verified in a spike against stapler
//! output").
//!
//! Plan pin, quoted verbatim from `milestones/HM-85.md`:
//!
//! > **A4** "A stapled bundle contains the ticket at the documented
//! > location and stapler validate accepts it (T3/T4)."

use std::path::Path;

use crate::error::{DistError, DistResult};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// The stapler delegate: drives `xcrun stapler` through any
/// [`ToolDriver`] — the real spawn on the macOS lane, the scripted fake
/// (and goldens) on the T2 lane.
pub struct StaplerDelegate<D: ToolDriver> {
    driver: D,
}

impl<D: ToolDriver> StaplerDelegate<D> {
    /// Builds the delegate over `driver`.
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// Stapes the bundle at `path` (`xcrun stapler staple <path>`).
    ///
    /// # Errors
    ///
    /// [`DistError::StaplerUnavailable`] when the spawn cannot run (the
    /// Linux lane), [`DistError::StaplerFailed`] when the tool itself
    /// exits non-zero (the detail carries the tool's stderr).
    pub fn staple(&self, path: &Path) -> DistResult<StapleOutcome> {
        let response = self.run(&["staple"], path)?;
        let detail = captured_detail(&response);
        if response.exit != 0 {
            return Err(DistError::StaplerFailed {
                exit: response.exit,
                detail,
            });
        }
        Ok(StapleOutcome {
            argv: Self::argv(&["staple"], path),
            exit: response.exit,
            detail,
        })
    }

    /// Validates the staple (`xcrun stapler validate <path>`). The
    /// verdict is an outcome, not an error: `accepted` is true only on
    /// the tool's exit 0, and a refusal carries the tool's detail (the
    /// man page's sysexits codes ride `exit`).
    ///
    /// # Errors
    ///
    /// [`DistError::StaplerUnavailable`] when the spawn cannot run.
    pub fn validate(&self, path: &Path) -> DistResult<StapleValidation> {
        let response = self.run(&["validate"], path)?;
        let detail = captured_detail(&response);
        Ok(StapleValidation {
            accepted: response.exit == 0,
            exit: response.exit,
            detail,
        })
    }

    /// The shared spawn: the documented stapler argv over the bundle
    /// path, through the driver seam.
    fn run(&self, verb: &[&str], path: &Path) -> DistResult<ToolResponse> {
        let argv_strings = Self::argv(verb, path);
        let argv = argv_strings.iter().map(String::as_str).collect::<Vec<_>>();
        let request = ToolRequest::new(
            &argv,
            path.parent().unwrap_or(Path::new(".")),
            "notary-staple",
        );
        self.driver
            .run(&request)
            .map_err(|diagnostic| DistError::StaplerUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }

    /// The stapler argv for `verb` over `path` (the same build the
    /// request and the outcome carry).
    fn argv(verb: &[&str], path: &Path) -> Vec<String> {
        let mut argv = vec!["xcrun".to_owned(), "stapler".to_owned()];
        argv.extend(verb.iter().map(|verb| (*verb).to_owned()));
        argv.push(path.display().to_string());
        argv
    }
}

/// The outcome of a successful staple: the argv that ran, the exit
/// status and the captured output.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StapleOutcome {
    /// The tool invocation (the documented `xcrun stapler staple` argv).
    pub argv: Vec<String>,
    /// The tool's exit status (0).
    pub exit: i32,
    /// The captured stdout/stderr text (empty on a quiet run).
    pub detail: String,
}

/// The verdict of a staple validation: an outcome, never an error.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StapleValidation {
    /// `stapler validate` accepted the bundle (exit 0).
    pub accepted: bool,
    /// The tool's exit status (the man page's sysexits codes: 65 data
    /// error, 66 missing input, 77 revoked ticket).
    pub exit: i32,
    /// The captured stdout/stderr text (the tool's own diagnostics).
    pub detail: String,
}

/// The captured stream text: stdout first, then stderr (the stapler
/// reports on both).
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
    use super::captured_detail;
    use hbr_exec::ToolResponse;

    #[test]
    fn the_captured_detail_joins_the_streams() {
        let response = ToolResponse {
            exit: 0,
            signal: None,
            stdout: b"stapled".to_vec(),
            stderr: Vec::new(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        };
        assert_eq!(captured_detail(&response), "stapled");
        let response = ToolResponse {
            exit: 0,
            signal: None,
            stdout: b"stapled".to_vec(),
            stderr: b"warning".to_vec(),
            dur: std::time::Duration::ZERO,
            stdout_spill: None,
            stderr_spill: None,
        };
        assert_eq!(captured_detail(&response), "stapled\nwarning");
    }
}
