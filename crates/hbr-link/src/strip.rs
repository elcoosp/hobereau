//! The strip action (HM-48 A4): release builds strip per settings and
//! journal the strip action. The policy consults the lowered settings
//! plan (`STRIP_INSTALLED_PRODUCT`, `DEPLOYMENT_POSTPROCESSING`,
//! `STRIP_STYLE`, the configuration) — stripping runs when the settings
//! say so, never by habit — and the action invokes the real `strip` tool
//! through the §5.4 seam with the `STRIP_STYLE` flag and the
//! repo-relative binary, journaling typed start/end events plus the
//! settings-evidence extension event.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use hbr_diag::Diagnostic;
use hbr_events::{Event, EventSink, Journal};
use hbr_exec::{ToolDriver, ToolRequest};
use hbr_fs::PathToken;

use crate::error::{LinkError, LinkResult};

/// The `STRIP_STYLE` lowering (HM-48 A4): the real `strip` flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum StripStyle {
    /// Strip everything (`STRIP_STYLE = all`; no flag — the strip
    /// default).
    #[default]
    All,
    /// Strip non-global symbols (`STRIP_STYLE = non-global`; `-x`).
    NonGlobal,
    /// Strip debug symbols only (`STRIP_STYLE = debugging`; `-S`).
    Debugging,
}

impl StripStyle {
    /// The flag the style lowers to (`None` for the strip default).
    #[must_use]
    pub fn flag(self) -> Option<&'static str> {
        match self {
            StripStyle::All => None,
            StripStyle::NonGlobal => Some("-x"),
            StripStyle::Debugging => Some("-S"),
        }
    }

    /// The canonical setting name (`all | non-global | debugging`), the
    /// journal's settings evidence.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            StripStyle::All => "all",
            StripStyle::NonGlobal => "non-global",
            StripStyle::Debugging => "debugging",
        }
    }

    /// Parses a `STRIP_STYLE` build setting.
    ///
    /// # Errors
    ///
    /// [`LinkError::StripRequestInvalid`] (`HBR-0722`) for a value
    /// outside the real set.
    pub fn from_setting(value: &str) -> LinkResult<Self> {
        match value {
            "all" => Ok(StripStyle::All),
            "non-global" => Ok(StripStyle::NonGlobal),
            "debugging" => Ok(StripStyle::Debugging),
            other => Err(LinkError::StripRequestInvalid {
                detail: format!("{other:?} is not one of all | non-global | debugging"),
            }),
        }
    }
}

/// The lowered strip settings (HM-48 A4): the booleans the settings
/// stack resolves to, filled by the caller (`STRIP_INSTALLED_PRODUCT`
/// defaulting per configuration, `DEPLOYMENT_POSTPROCESSING`,
/// `STRIP_STYLE`, the configuration name).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripPlan {
    /// `STRIP_INSTALLED_PRODUCT` resolves to `YES` (explicitly, or the
    /// Release default applied by the caller).
    pub strip_installed_product: bool,
    /// `DEPLOYMENT_POSTPROCESSING` resolves to `YES`.
    pub deployment_postprocessing: bool,
    /// The lowered `STRIP_STYLE`.
    pub strip_style: StripStyle,
    /// The configuration name (`Debug`/`Release`), for the journal's
    /// evidence.
    pub configuration: String,
}

/// The strip policy decision for one settings plan.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StripDecision {
    /// The settings say strip: run the strip action.
    Strip,
    /// The settings say skip, with the reason the journal records.
    Skip {
        /// Why the strip action does not run.
        reason: String,
    },
}

/// Consults the strip policy (HM-48 A4: "Release builds strip per
/// settings"): the strip action runs when the settings resolve
/// `STRIP_INSTALLED_PRODUCT` to `YES` — an explicit `YES`, or the
/// Release default with post-processing enabled. Every other
/// combination skips, and the reason names the settings.
#[must_use]
pub fn strip_decision(plan: &StripPlan) -> StripDecision {
    if plan.strip_installed_product {
        StripDecision::Strip
    } else if plan.configuration == "Release" && plan.deployment_postprocessing {
        StripDecision::Skip {
            reason: "STRIP_INSTALLED_PRODUCT resolves to NO while DEPLOYMENT_POSTPROCESSING \
                     is YES — the settings say skip"
                .to_owned(),
        }
    } else {
        StripDecision::Skip {
            reason: format!(
                "{} builds with STRIP_INSTALLED_PRODUCT=NO carry their debug info in place",
                plan.configuration
            ),
        }
    }
}

/// The Xcode default for `STRIP_INSTALLED_PRODUCT` (HM-48 A4: release
/// builds strip by default): `YES` for Release, `NO` otherwise.
#[must_use]
pub fn default_strip_installed_product(configuration: &str) -> bool {
    configuration == "Release"
}

/// The strip request (HM-48 A4): the binary to strip and the lowered
/// style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StripRequest {
    /// The binary's repo-relative token (`build/bin/HelloApp`); the
    /// strip modifies it in place, as the real strip does.
    pub binary: String,
    /// The lowered `STRIP_STYLE`.
    pub strip_style: StripStyle,
}

impl StripRequest {
    /// Validates the request.
    ///
    /// # Errors
    ///
    /// [`LinkError::StripRequestInvalid`] (`HBR-0722`) for a non-token
    /// binary.
    pub fn validate(&self) -> LinkResult<()> {
        PathToken::new(&self.binary).map_err(|_| LinkError::StripRequestInvalid {
            detail: format!("binary {:?} is not a repo-relative token", self.binary),
        })?;
        Ok(())
    }
}

/// Synthesizes the real strip argv (HM-48 A4): the tool path, the
/// `STRIP_STYLE` flag (when the style lowers to one) and the
/// repo-relative binary.
///
/// # Errors
///
/// [`LinkError::StripRequestInvalid`] (`HBR-0722`) when the request
/// fails validation.
pub fn build_strip_argv(tool: &Path, req: &StripRequest) -> LinkResult<Vec<String>> {
    req.validate()?;
    let mut argv = vec![tool.display().to_string()];
    if let Some(flag) = req.strip_style.flag() {
        argv.push(flag.to_owned());
    }
    argv.push(req.binary.clone());
    Ok(argv)
}

/// The strip tool driver (HM-48): the tool path, the worktree root and
/// the §5.4 driver.
pub struct StripTool {
    strip_path: PathBuf,
    root: PathBuf,
    driver: Arc<dyn ToolDriver>,
}

impl StripTool {
    /// Builds the tool over an explicit strip path.
    #[must_use]
    pub fn new(strip_path: PathBuf, root: PathBuf, driver: Arc<dyn ToolDriver>) -> Self {
        StripTool {
            strip_path,
            root,
            driver,
        }
    }

    /// Builds the tool from a developer dir (§5.5 layout).
    #[must_use]
    pub fn from_developer_dir(
        developer_dir: &Path,
        root: PathBuf,
        driver: Arc<dyn ToolDriver>,
    ) -> Self {
        let strip_path = developer_dir.join("Toolchains/XcodeDefault.xctoolchain/usr/bin/strip");
        StripTool::new(strip_path, root, driver)
    }
}

/// Runs the strip action (HM-48 A4): journals the typed start/end events
/// (domain `strip`, action id `strip:<binary file name>`) plus the
/// settings-evidence extension event, then invokes the tool through the
/// §5.4 seam. The journal emits never change the verdict.
///
/// # Errors
///
/// A [`Diagnostic`] with a registered HBR code: `HBR-0722` for an
/// invalid request, `HBR-0705`/`HBR-0706` for tool/output failures.
pub fn run_strip(
    tool: &StripTool,
    req: &StripRequest,
    journal: &Journal,
    plan: &StripPlan,
) -> Result<(), Diagnostic> {
    req.validate().map_err(|e| e.diagnostic())?;
    let action_id = format!(
        "strip:{}",
        Path::new(&req.binary).file_name().map_or_else(
            || req.binary.clone(),
            |name| name.to_string_lossy().into_owned()
        )
    );
    journal.emit(Event::ActionStart {
        action_id: action_id.clone(),
        domain: "strip".to_owned(),
        key: String::new(),
        deps: Vec::new(),
    });
    journal.emit(Event::Extension {
        kind: "strip_settings".to_owned(),
        fields: [
            ("action_id", Value::from(action_id.as_str())),
            ("style", Value::from(plan.strip_style.as_str())),
            ("configuration", Value::from(plan.configuration.as_str())),
            (
                "strip_installed_product",
                Value::from(plan.strip_installed_product),
            ),
            (
                "deployment_postprocessing",
                Value::from(plan.deployment_postprocessing),
            ),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect(),
    });
    let argv = build_strip_argv(&tool.strip_path, req).map_err(|e| e.diagnostic())?;
    let request = ToolRequest {
        argv,
        cwd: tool.root.clone(),
        tag: "link".to_owned(),
        ..ToolRequest::default()
    };
    let response = tool.driver.run(&request)?;
    let verdict = if response.exit != 0 {
        Err(LinkError::ToolFailed {
            detail: format!(
                "strip exited {}: {}",
                response.exit,
                String::from_utf8_lossy(&response.stderr).trim()
            ),
        }
        .diagnostic())
    } else {
        let stripped = std::fs::read(tool.root.join(&req.binary)).map_err(|e| {
            LinkError::OutputInvalid {
                detail: format!("{}: {e}", req.binary),
            }
            .diagnostic()
        })?;
        crate::linker::parse_macho(&stripped).map_err(|e| e.diagnostic())
    };
    journal.emit(Event::ActionEnd {
        action_id,
        domain: "strip".to_owned(),
        key: String::new(),
        dur_ms: 0,
    });
    verdict
}
