//! The xctrace wrapper (HM-95): the profiling lane's record, export
//! and template-listing verbs plan their documented argv and ride the
//! sanctioned `hbr-exec` [`hbr_exec::ToolDriver`] seam (HM-07 A1: the
//! only process spawns live in hbr-exec), so the macOS lane gets the
//! real spawn, the T2 lane replays the scripted fake, and any host
//! without the tool gets a typed refusal. The argv forms follow the
//! `xctrace(1)` man page: `record` takes `--template` (name or path),
//! `--output`, `--device` (name or UDID), `--time-limit` and
//! `--append-run`; `--launch -- <program> [args...]` is passed LAST
//! ("This option should be passed as the last one in the xctrace
//! command invocation"); `--attach` names the running process's pid
//! or name; `export` rides `--input`/`--xpath` with the predicate
//! form the man page demonstrates
//! (`/trace-toc/run[@number="1"]/data/table[@schema="time-profile"]`).
//!
//! Plan pin, quoted verbatim from `milestones/HM-95.md`:
//!
//! > **A1** "xctrace is invoked with documented argv for launch,
//! > attach and device targets (golden)."
//!
//! > **A3** "Missing templates or instruments produce a typed
//! > diagnostic listing the available templates."

use std::path::{Path, PathBuf};

use crate::error::{DeviceError, DeviceResult};
use hbr_exec::{ToolDriver, ToolRequest, ToolResponse};

/// The argv0 every xctrace invocation rides (`xcrun`).
pub const XCTRACE_ARGV0: &str = "xcrun";

/// The Time Profiler table's `XPath`: the man page's documented
/// predicate form over the trace's table of contents.
pub const TIME_PROFILE_XPATH: &str =
    "/trace-toc/run[@number=\"1\"]/data/table[@schema=\"time-profile\"]";

/// The trace table-of-contents `XPath` (`--toc` exports the same
/// selection).
pub const TOC_XPATH: &str = "/trace-toc";

/// The record target (HM-95 A1): launch the named program (the argv
/// list rides after the `--launch --` separator, last in the
/// invocation), or attach the running process by pid or name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordTarget {
    /// Launch and record the program with the provided argument list
    /// (`--launch --`).
    Launch {
        /// The program's path (the man page's "name or path").
        program: String,
        /// The program's arguments (each rides verbatim after the
        /// `--` separator).
        args: Vec<String>,
    },
    /// Attach and record the running process named by pid or name
    /// (`--attach`).
    Attach {
        /// The pid or process name the man page's `--attach` takes.
        target: String,
    },
}

/// The planned `xctrace record` invocation (HM-95 A1): the template
/// (name or path), the output trace, the optional device, the
/// optional time limit and append-run, and the target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecordPlan {
    /// The trace template's name or path (`--template`).
    pub template: String,
    /// The trace's output path (`--output`).
    pub output: PathBuf,
    /// The recording device's name or UDID (`--device`); `None`
    /// records on the local device.
    pub device: Option<String>,
    /// The recording's time limit (`--time-limit`, e.g. `5s`).
    pub time_limit: Option<String>,
    /// Target an existing trace file for another run
    /// (`--append-run`).
    pub append_run: bool,
    /// The launch or attach target.
    pub target: RecordTarget,
}

impl RecordPlan {
    /// Validates the plan's fields (the typed refusal rides the run
    /// spec's registered code — an empty template, an empty output,
    /// an empty device or attach target, an empty time limit, or an
    /// empty launch program).
    ///
    /// # Errors
    ///
    /// [`DeviceError::SpecInvalid`] when any named field is empty.
    pub fn validate(&self) -> DeviceResult<()> {
        let invalid = |detail: String| DeviceError::SpecInvalid { detail };
        if self.template.trim().is_empty() {
            return Err(invalid("the template is empty".to_owned()));
        }
        if self.output.as_os_str().is_empty() {
            return Err(invalid("the output trace path is empty".to_owned()));
        }
        if let Some(device) = &self.device
            && device.trim().is_empty()
        {
            return Err(invalid("the device is empty".to_owned()));
        }
        if let Some(limit) = &self.time_limit
            && limit.trim().is_empty()
        {
            return Err(invalid("the time limit is empty".to_owned()));
        }
        match &self.target {
            RecordTarget::Launch { program, args } => {
                if program.trim().is_empty() {
                    return Err(invalid("the launch program is empty".to_owned()));
                }
                for arg in args {
                    if arg.is_empty() {
                        return Err(invalid(
                            "the launch argv carries an empty argument".to_owned(),
                        ));
                    }
                }
            }
            RecordTarget::Attach { target } => {
                if target.trim().is_empty() {
                    return Err(invalid("the attach target is empty".to_owned()));
                }
            }
        }
        Ok(())
    }
}

/// Builds the documented `xcrun xctrace record …` argv for the plan
/// (HM-95 A1): `--template`/`--output` first, the optional
/// `--device`, `--time-limit` and `--append-run`, and the target
/// last — `--launch --` takes the program and its argument list at
/// the invocation's end (the man page's ordering note), `--attach`
/// names the pid-or-name.
///
/// # Errors
///
/// [`DeviceError::SpecInvalid`] when the plan carries an empty
/// field (validated first — no argv is spelled from an invalid plan).
pub fn record_argv(plan: &RecordPlan) -> DeviceResult<Vec<String>> {
    plan.validate()?;
    let mut argv = vec![
        XCTRACE_ARGV0.to_owned(),
        "xctrace".to_owned(),
        "record".to_owned(),
        "--template".to_owned(),
        plan.template.clone(),
        "--output".to_owned(),
        plan.output.display().to_string(),
    ];
    if let Some(device) = &plan.device {
        argv.push("--device".to_owned());
        argv.push(device.clone());
    }
    if let Some(limit) = &plan.time_limit {
        argv.push("--time-limit".to_owned());
        argv.push(limit.clone());
    }
    if plan.append_run {
        argv.push("--append-run".to_owned());
    }
    match &plan.target {
        RecordTarget::Launch { program, args } => {
            // The man page: `--launch` is passed last, the program and
            // its arguments after the `--` separator.
            argv.push("--launch".to_owned());
            argv.push("--".to_owned());
            argv.push(program.clone());
            argv.extend(args.iter().cloned());
        }
        RecordTarget::Attach { target } => {
            argv.push("--attach".to_owned());
            argv.push(target.clone());
        }
    }
    Ok(argv)
}

/// Builds the documented `xcrun xctrace export …` argv for the trace
/// and the `XPath` selection (`--input`/`--xpath`; the man page's
/// predicate form).
#[must_use]
pub fn export_argv(trace: &Path, xpath: &str) -> Vec<String> {
    vec![
        XCTRACE_ARGV0.to_owned(),
        "xctrace".to_owned(),
        "export".to_owned(),
        "--input".to_owned(),
        trace.display().to_string(),
        "--xpath".to_owned(),
        xpath.to_owned(),
    ]
}

/// Builds the documented table-of-contents export argv (`--toc`).
#[must_use]
pub fn toc_argv(trace: &Path) -> Vec<String> {
    vec![
        XCTRACE_ARGV0.to_owned(),
        "xctrace".to_owned(),
        "export".to_owned(),
        "--input".to_owned(),
        trace.display().to_string(),
        "--toc".to_owned(),
    ]
}

/// One template the listing carries (`xctrace list templates`): the
/// plain form is one template name per line; the `--verbose`
/// descriptions are not parsed (the plain listing is the T2 shape).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TemplateInfo {
    /// The template's name (the value `--template` takes).
    pub name: String,
}

/// Parses the documented `list templates` output: every non-empty
/// trimmed line is a template name, in the tool's order (the listing
/// is the authority on this host — A3's refusal lists it verbatim).
#[must_use]
pub fn parse_template_list(stdout: &str) -> Vec<TemplateInfo> {
    stdout
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(|line| TemplateInfo {
            name: line.to_owned(),
        })
        .collect()
}

/// The captured-output detail a failed verb carries (the tool's own
/// diagnostics ride the typed refusal — never dropped).
fn captured_detail(response: &ToolResponse) -> String {
    let stderr = String::from_utf8_lossy(&response.stderr);
    let stdout = String::from_utf8_lossy(&response.stdout);
    let mut detail = stderr.trim().to_owned();
    if detail.is_empty() {
        stdout.trim().clone_into(&mut detail);
    }
    if detail.is_empty() {
        detail = format!("exit {}", response.exit);
    }
    detail
}

/// The xctrace verb runner over any [`hbr_exec::ToolDriver`] (HM-95):
/// the real spawn on the macOS lane, the scripted fake at the T2
/// lane, a typed refusal on hosts without the tool.
pub struct XctraceRunner<D: ToolDriver> {
    driver: D,
}

impl<D: ToolDriver> XctraceRunner<D> {
    /// Builds the runner over `driver`.
    #[must_use]
    pub fn new(driver: D) -> Self {
        Self { driver }
    }

    /// The shared spawn: the argv through the driver seam with the
    /// empty env (xctrace takes no child-env passing). Spawn
    /// failures map to [`DeviceError::XctraceUnavailable`] (the
    /// instrument missing on this host).
    ///
    /// # Errors
    ///
    /// [`DeviceError::XctraceUnavailable`] when the spawn cannot run.
    fn run(&self, argv: &[String]) -> DeviceResult<ToolResponse> {
        let refs: Vec<&str> = argv.iter().map(String::as_str).collect();
        let request = ToolRequest::new(&refs, Path::new("."), "xctrace");
        self.driver
            .run(&request)
            .map_err(|diagnostic| DeviceError::XctraceUnavailable {
                detail: diagnostic.message().to_owned(),
            })
    }

    /// The verb's shared failure mapping: a non-zero exit maps to the
    /// typed verb error carrying the tool's captured output.
    fn verb_failure(response: &ToolResponse) -> DeviceError {
        DeviceError::XctraceVerbFailed {
            detail: captured_detail(response),
        }
    }

    /// Lists the templates the tool carries (`xcrun xctrace list
    /// templates`) — the authority A3's refusal names.
    ///
    /// # Errors
    ///
    /// [`DeviceError::XctraceUnavailable`] when the spawn cannot run;
    /// [`DeviceError::XctraceVerbFailed`] when the tool exits
    /// non-zero.
    pub fn list_templates(&self) -> DeviceResult<Vec<TemplateInfo>> {
        let argv = vec![
            XCTRACE_ARGV0.to_owned(),
            "xctrace".to_owned(),
            "list".to_owned(),
            "templates".to_owned(),
        ];
        let response = self.run(&argv)?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response));
        }
        Ok(parse_template_list(&String::from_utf8_lossy(
            &response.stdout,
        )))
    }

    /// Resolves the recording template by name (HM-95 A3): the
    /// unknown name refuses typed with EVERY available template
    /// listed in the detail — the diagnostic is the listing.
    ///
    /// # Errors
    ///
    /// [`DeviceError::XctraceTemplateMissing`] when the listing
    /// carries no such name (the listing failures ride their own
    /// codes).
    pub fn resolve_template(&self, name: &str) -> DeviceResult<TemplateInfo> {
        let templates = self.list_templates()?;
        let found = templates.iter().find(|t| t.name == name);
        if let Some(info) = found {
            return Ok(info.clone());
        }
        let available = templates
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        Err(DeviceError::XctraceTemplateMissing {
            detail: format!("{name} (requested); available: {available}"),
        })
    }

    /// Records the plan (`xcrun xctrace record …` with the planned
    /// argv): the trace lands at the plan's output path. The
    /// recording's stdout (a launched app's output) is returned as
    /// the captured body the caller may stream.
    ///
    /// # Errors
    ///
    /// [`DeviceError::SpecInvalid`] when the plan carries an
    /// empty field; [`DeviceError::XctraceUnavailable`] when the
    /// spawn cannot run; [`DeviceError::XctraceVerbFailed`] when the
    /// tool exits non-zero.
    pub fn record(&self, plan: &RecordPlan) -> DeviceResult<String> {
        let argv = record_argv(plan)?;
        let response = self.run(&argv)?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response));
        }
        Ok(String::from_utf8_lossy(&response.stdout).trim().to_owned())
    }

    /// Exports the trace's Time Profiler table through the
    /// documented `XPath` (the body [`crate::profile::
    /// parse_time_profile_export`] consumes).
    ///
    /// # Errors
    ///
    /// [`DeviceError::XctraceUnavailable`] when the spawn cannot run;
    /// [`DeviceError::XctraceVerbFailed`] when the tool exits
    /// non-zero (the man page: the command fails when the `XPath`
    /// matches nothing).
    pub fn export_time_profile(&self, trace: &Path) -> DeviceResult<String> {
        let argv = export_argv(trace, TIME_PROFILE_XPATH);
        let response = self.run(&argv)?;
        if response.exit != 0 {
            return Err(Self::verb_failure(&response));
        }
        Ok(String::from_utf8_lossy(&response.stdout).into_owned())
    }
}
