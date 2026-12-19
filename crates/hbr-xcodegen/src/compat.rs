//! The `xcodebuild` compatibility surface (HM-111): the parser for the
//! compat argv, the refusal types (`HBR-2505`..`2507`), the recorded
//! exit codes and markers, and the `-list` / `-showBuildSettings`
//! renderings.
//!
//! The shim's discipline is the plan's P2 ("never silently skip") applied
//! to the xcodebuild argv: a flag the surface does not define refuses
//! typed (`HBR-2505`) instead of being dropped, an invocation whose shape
//! cannot be parsed refuses (`HBR-2506`) instead of guessing, and a
//! project surface that cannot lower refuses (`HBR-2507`) instead of
//! building the wrong thing. Every flag on the surface has a row in
//! [`COMPAT_ROWS`] and the checked-in `docs/XCODEBUILD-COMPAT.md` — the
//! A1 ratchet that keeps parity work enumerable ("parity is endless" is
//! mitigated by the table, never by prose).
//!
//! The recorded xcodebuild shapes the module reproduces for fixture runs
//! (A3): the `** BUILD SUCCEEDED **` / `** BUILD FAILED **` markers, exit
//! 0 for success and 65 for a failed build/test action (the code CI
//! systems key off). A typed refusal exits with hobereau's usage code 2 —
//! the recorded deviation, carried by the table's refusal rows.
//!
//! The `-showBuildSettings` renderings (A4) carry the settings-oracle
//! shape: HM-39's `settings-oracle-capture-v1` records the resolved
//! settings as a string-valued map captured from the real
//! `xcodebuild -showBuildSettings -json` output, whose per-target objects
//! carry `action`, `target` and the flattened `buildSettings` map. The
//! renderer emits that array-of-targets shape; the runner fills it from
//! the real `hbr_model::resolved_settings` engine over the full catalog.

use std::collections::BTreeMap;
use std::fmt::Write as FmtWrite;

use crate::error::{XcodegenError, XcodegenResult};

/// The `build` action (`xcodebuild build`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The `build` action: plan, compile, link, bundle.
    Build,
    /// The `test` action: run the project's test targets.
    Test,
    /// The `archive` action: build and seal the scheme into the archive
    /// bundle.
    Archive,
    /// The `clean` action: drop the derived state.
    Clean,
}

impl Action {
    /// The action word as the xcodebuild surface spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Action::Build => "build",
            Action::Test => "test",
            Action::Archive => "archive",
            Action::Clean => "clean",
        }
    }
}

/// One parsed `xcodebuild` invocation: the flags the compat surface
/// defines, the action (defaulting to [`Action::Build`] when neither an
/// action nor a query surface is named — the recorded default), and the
/// `KEY=VALUE` overrides riding the settings stack's CLI layer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Invocation {
    /// The named action; `None` when a query surface takes the
    /// invocation.
    pub action: Option<Action>,
    /// The `-project PATH` selector: the `.xcodeproj` to lower.
    pub project: Option<String>,
    /// The `-workspace PATH` selector: the `.xcworkspace` container.
    pub workspace: Option<String>,
    /// The `-scheme NAME` filter (one shared scheme per native target).
    pub scheme: Option<String>,
    /// The `-target NAME` filter (one target only).
    pub target: Option<String>,
    /// The `-configuration NAME` filter (`Debug`/`Release`).
    pub configuration: Option<String>,
    /// The `-destination SPEC` (recorded on the report; the simulator and
    /// device routing ride the device crate's lanes).
    pub destination: Option<String>,
    /// The `-sdk NAME` selector (`macosx` default).
    pub sdk: Option<String>,
    /// The `-derivedDataPath PATH`: the scratch/cache root for the run.
    pub derived_data_path: Option<String>,
    /// The `-resultBundlePath PATH`: the test `.xcresult` path or the
    /// archive `.xcarchive` output path.
    pub result_bundle_path: Option<String>,
    /// `-quiet`: suppress the human chatter; the markers still print.
    pub quiet: bool,
    /// `-json`: the machine rendering for the query surfaces.
    pub json: bool,
    /// The named query surface, if any: `-list` or
    /// `-showBuildSettings` (the surfaces take the invocation alone).
    pub query: Option<Query>,
    /// The `KEY=VALUE` overrides (the settings stack's CLI layer).
    pub overrides: BTreeMap<String, String>,
}

/// The query surface the invocation names (the pieces that answer
/// without running the pipeline).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Query {
    /// `-list`: the project's targets, build configurations and schemes.
    List,
    /// `-showBuildSettings`: the resolved settings (the oracle shape).
    ShowBuildSettings,
}

impl Invocation {
    /// Whether the invocation names a query surface (`-list` or
    /// `-showBuildSettings`): the surfaces take the invocation alone.
    #[must_use]
    pub const fn is_query(&self) -> bool {
        self.query.is_some()
    }
}

/// Parses the compat argv into an [`Invocation`].
///
/// The rules (each carried by a `COMPAT_ROWS` row or the refusal text):
/// `-flag value` flags consume the next token; `-quiet`/`-json`/`-list`/
/// `-showBuildSettings` are boolean; `build`/`test`/`archive`/`clean` are
/// the actions; `KEY=VALUE` tokens ride the CLI layer; any other token
/// refuses (a `-flag` with [`XcodegenError::CompatFlagRefused`], a bare
/// word with [`XcodegenError::CompatInvocationIncomplete`]). Two actions,
/// two query surfaces, an action plus a query surface, or `-project` plus
/// `-workspace` together refuse — the shim runs one piece of work per
/// invocation and never silently overrides a caller's word. With no
/// action and no query surface, `build` is assumed (the recorded
/// default).
///
/// # Errors
///
/// [`XcodegenError::CompatFlagRefused`] for an undefined `-flag`,
/// [`XcodegenError::CompatInvocationIncomplete`] for a dangling value, a
/// bare word that is neither action nor override, contradictory
/// combinations, or the ambiguous selector pair, and
/// [`XcodegenError::CompatProjectRefused`] for a `-project`/`-workspace`
/// value outside the `.xcodeproj`/`.xcworkspace` shapes.
pub fn parse_invocation(argv: &[String]) -> XcodegenResult<Invocation> {
    let mut invocation = Invocation::default();
    let mut action: Option<Action> = None;
    let mut index = 0usize;
    while index < argv.len() {
        let token = argv[index].as_str();
        index += 1;
        match token {
            "-project" | "-workspace" => {
                let value = next_value(argv, &mut index, token)?;
                if token == "-project" {
                    if invocation.project.is_some() || invocation.workspace.is_some() {
                        return Err(XcodegenError::CompatInvocationIncomplete {
                            detail: "the invocation names both -project and -workspace; \
                                     name exactly one container"
                                .to_owned(),
                        });
                    }
                    if !value.ends_with(".xcodeproj") {
                        return Err(XcodegenError::CompatProjectRefused {
                            detail: format!("-project {value:?} is not the `.xcodeproj` shape"),
                        });
                    }
                    invocation.project = Some(value);
                } else {
                    if invocation.workspace.is_some() || invocation.project.is_some() {
                        return Err(XcodegenError::CompatInvocationIncomplete {
                            detail: "the invocation names both -project and -workspace; \
                                     name exactly one container"
                                .to_owned(),
                        });
                    }
                    if !value.ends_with(".xcworkspace") {
                        return Err(XcodegenError::CompatProjectRefused {
                            detail: format!("-workspace {value:?} is not the `.xcworkspace` shape"),
                        });
                    }
                    invocation.workspace = Some(value);
                }
            }
            "-scheme" => {
                invocation.scheme = Some(next_value(argv, &mut index, token)?);
            }
            "-target" => {
                invocation.target = Some(next_value(argv, &mut index, token)?);
            }
            "-configuration" => {
                invocation.configuration = Some(next_value(argv, &mut index, token)?);
            }
            "-destination" => {
                invocation.destination = Some(next_value(argv, &mut index, token)?);
            }
            "-sdk" => {
                invocation.sdk = Some(next_value(argv, &mut index, token)?);
            }
            "-derivedDataPath" => {
                invocation.derived_data_path = Some(next_value(argv, &mut index, token)?);
            }
            "-resultBundlePath" => {
                invocation.result_bundle_path = Some(next_value(argv, &mut index, token)?);
            }
            "-quiet" => invocation.quiet = true,
            "-json" => invocation.json = true,
            "-list" => set_query(&mut invocation, Query::List)?,
            "-showBuildSettings" => set_query(&mut invocation, Query::ShowBuildSettings)?,
            "build" | "test" | "archive" | "clean" => {
                let parsed = match token {
                    "build" => Action::Build,
                    "test" => Action::Test,
                    "archive" => Action::Archive,
                    _ => Action::Clean,
                };
                if let Some(previous) = action.replace(parsed) {
                    return Err(XcodegenError::CompatInvocationIncomplete {
                        detail: format!(
                            "the invocation names two actions ({}, {}); xcodebuild runs \
                             one action per invocation",
                            previous.as_str(),
                            token
                        ),
                    });
                }
            }
            _ => {
                if let Some((key, value)) = token.split_once('=') {
                    if key.is_empty() || key.starts_with('-') {
                        return Err(XcodegenError::CompatInvocationIncomplete {
                            detail: format!(
                                "the override token {token:?} carries an \
                                             unusable key; the shape is KEY=VALUE"
                            ),
                        });
                    }
                    invocation
                        .overrides
                        .insert(key.to_owned(), value.to_owned());
                    continue;
                }
                if token.starts_with('-') {
                    return Err(XcodegenError::CompatFlagRefused {
                        detail: format!(
                            "{token}; the surface defines {} and the boolean flags \
                             -quiet, -json, -list and -showBuildSettings",
                            HANDLED_FLAGS.join(", "),
                        ),
                    });
                }
                return Err(XcodegenError::CompatInvocationIncomplete {
                    detail: format!(
                        "the token {token:?} is neither a supported action \
                         (build, test, archive, clean) nor a KEY=VALUE override"
                    ),
                });
            }
        }
    }
    // The action-plus-query combination refuses (the two-query-surface
    // case refuses at the token, in `set_query`).
    if let Some(named) = action
        && invocation.is_query()
    {
        return Err(XcodegenError::CompatInvocationIncomplete {
            detail: format!(
                "the invocation names the action {} and a query surface; the \
                 query surfaces take the invocation alone",
                named.as_str()
            ),
        });
    }
    invocation.action = action.or(if invocation.is_query() {
        None
    } else {
        Some(Action::Build)
    });
    Ok(invocation)
}

/// Sets the invocation's query surface; a second one refuses (the
/// surfaces never combine).
fn set_query(invocation: &mut Invocation, query: Query) -> XcodegenResult<()> {
    if invocation.query.replace(query).is_some() {
        return Err(XcodegenError::CompatInvocationIncomplete {
            detail: "the invocation names two query surfaces (-list and \
                     -showBuildSettings); the surfaces never combine"
                .to_owned(),
        });
    }
    Ok(())
}

/// Consumes the token after `flag` (the `-flag value` shape); a missing
/// value refuses instead of guessing.
fn next_value(argv: &[String], index: &mut usize, flag: &str) -> XcodegenResult<String> {
    match argv.get(*index) {
        Some(value) => {
            *index += 1;
            Ok(value.clone())
        }
        None => Err(XcodegenError::CompatInvocationIncomplete {
            detail: format!("{flag} is the `-flag value` shape and names no value"),
        }),
    }
}

/// The `** BUILD SUCCEEDED **` marker: the recorded xcodebuild success
/// shape, printed on stdout for a fixture run that built.
pub const BUILD_SUCCEEDED_MARKER: &str = "** BUILD SUCCEEDED **";

/// The `** BUILD FAILED **` marker: the recorded xcodebuild failure
/// shape, printed for a build/test action that failed.
pub const BUILD_FAILED_MARKER: &str = "** BUILD FAILED **";

/// Exit 0: the action succeeded.
pub const EXIT_SUCCESS: i32 = 0;

/// Exit 65: the build/test action failed (the recorded xcodebuild code
/// every CI system keys off).
pub const EXIT_BUILD_FAILED: i32 = 65;

/// Exit 2: a typed refusal (hobereau's usage code — the recorded
/// deviation from xcodebuild, carried by the table's refusal rows).
pub const EXIT_REFUSED: i32 = 2;

/// The compat-table status: the surface piece is handled (the runner
/// maps it onto real work) or refused (the shim refuses typed with a
/// fix, never ignoring it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompatStatus {
    /// The piece is handled; the `note` records the hobereau mapping.
    Handled,
    /// The piece is refused; the `fix` names what to do instead.
    Refused,
}

/// One row of the compatibility table: a surface piece, its status and
/// the fixture (pin test) that exercises it. The A1 ratchet: every flag
/// handled in code has a row, the checked-in `docs/XCODEBUILD-COMPAT.md`
/// lists the same rows, and a test enforces the agreement — parity work
/// is a table edit, never prose drift.
#[derive(Clone, Copy, Debug)]
pub struct CompatRow {
    /// The surface piece the row describes.
    pub flag: &'static str,
    /// The status.
    pub status: CompatStatus,
    /// The fixture (pin test) that exercises the row.
    pub fixture: &'static str,
}

/// The `-flag value` flags the parser handles — the single source of
/// truth the parser's match arms and the table agree on.
pub const HANDLED_FLAGS: &[&str] = &[
    "-project",
    "-workspace",
    "-scheme",
    "-target",
    "-configuration",
    "-destination",
    "-sdk",
    "-derivedDataPath",
    "-resultBundlePath",
];

/// The actions the parser handles.
pub const ACTIONS: &[&str] = &["build", "test", "archive", "clean"];

/// The build configurations the shim (and the generated projects) carry:
/// the single source of truth the `-list` surface and the generator's
/// configuration lists agree on.
pub const CONFIGURATIONS: &[&str] = &["Debug", "Release"];

/// The compatibility table (A1): one row per surface piece. A test
/// enforces that every flag handled in code has a row here and that the
/// checked-in `docs/XCODEBUILD-COMPAT.md` lists the same rows with the
/// same statuses and fixtures.
pub const COMPAT_ROWS: &[CompatRow] = &[
    CompatRow {
        flag: "-project",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "-workspace",
        status: CompatStatus::Handled,
        fixture: "b_workspace_selection_builds",
    },
    CompatRow {
        flag: "-scheme",
        status: CompatStatus::Handled,
        fixture: "b_archive_seals_the_scheme",
    },
    CompatRow {
        flag: "-target",
        status: CompatStatus::Handled,
        fixture: "b_show_build_settings_json_matches_the_oracle_shape",
    },
    CompatRow {
        flag: "-configuration",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "-destination",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "-sdk",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "-derivedDataPath",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "-resultBundlePath",
        status: CompatStatus::Handled,
        fixture: "b_archive_seals_the_scheme",
    },
    CompatRow {
        flag: "-quiet",
        status: CompatStatus::Handled,
        fixture: "b_quiet_suppresses_the_chatter",
    },
    CompatRow {
        flag: "-json",
        status: CompatStatus::Handled,
        fixture: "a4_show_build_settings_json_matches_the_settings_oracle_shape",
    },
    CompatRow {
        flag: "-list",
        status: CompatStatus::Handled,
        fixture: "b_list_shows_targets_configurations_and_schemes",
    },
    CompatRow {
        flag: "-showBuildSettings",
        status: CompatStatus::Handled,
        fixture: "a4_show_build_settings_json_matches_the_settings_oracle_shape",
    },
    CompatRow {
        flag: "KEY=VALUE",
        status: CompatStatus::Handled,
        fixture: "b_key_value_overrides_reach_the_settings",
    },
    CompatRow {
        flag: "build",
        status: CompatStatus::Handled,
        fixture: "b_build_succeeds_with_the_xcodebuild_markers",
    },
    CompatRow {
        flag: "test",
        status: CompatStatus::Handled,
        fixture: "b_test_without_test_targets_fails_honestly",
    },
    CompatRow {
        flag: "archive",
        status: CompatStatus::Handled,
        fixture: "b_archive_seals_the_scheme",
    },
    CompatRow {
        flag: "clean",
        status: CompatStatus::Handled,
        fixture: "b_clean_clears_the_derived_state",
    },
    CompatRow {
        flag: "(no action)",
        status: CompatStatus::Handled,
        fixture: "no_action_defaults_to_build",
    },
    CompatRow {
        flag: "--install-shim PATH",
        status: CompatStatus::Handled,
        fixture: "b_install_shim_is_opt_in_and_refuses_to_clobber",
    },
    CompatRow {
        flag: "any other -flag",
        status: CompatStatus::Refused,
        fixture: "a2_unsupported_flags_are_refused_with_a_fix",
    },
    CompatRow {
        flag: "any bare word that is not an action",
        status: CompatStatus::Refused,
        fixture: "a2_unknown_bare_word_is_refused",
    },
    CompatRow {
        flag: "repeated `-flag value`",
        status: CompatStatus::Handled,
        fixture: "b_repeated_flag_takes_the_last_occurrence",
    },
];

/// The `-list` document: the lowered project's name and its targets,
/// build configurations and schemes (one shared scheme per native
/// target, the HM-110 rule).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ListDocument {
    /// The project display name.
    pub project_name: String,
    /// The target names, sorted.
    pub targets: Vec<String>,
    /// The build configuration names (`Debug`/`Release`).
    pub configurations: Vec<String>,
    /// The scheme names, sorted.
    pub schemes: Vec<String>,
}

/// Renders the `-list` text surface: the recorded `Information about
/// project …` shape with the Targets / Build Configurations / Schemes
/// sections and the recorded default-configuration sentence.
#[must_use]
pub fn render_list_text(document: &ListDocument) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Information about project \"{}\":",
        document.project_name
    );
    let _ = writeln!(out, "    Targets:");
    for target in &document.targets {
        let _ = writeln!(out, "        {target}");
    }
    out.push('\n');
    let _ = writeln!(out, "    Build Configurations:");
    for configuration in &document.configurations {
        let _ = writeln!(out, "        {configuration}");
    }
    out.push('\n');
    let _ = writeln!(
        out,
        "    If no build configuration is specified and -scheme is not passed then \
         \"Release\" is used."
    );
    out.push('\n');
    let _ = writeln!(out, "    Schemes:");
    for scheme in &document.schemes {
        let _ = writeln!(out, "        {scheme}");
    }
    out
}

/// Renders the `-list -json` surface: the recorded shape — one object
/// with the `project` key carrying `name`, `targets`, `configurations`
/// and `schemes`.
///
/// # Panics
///
/// Panics only if the serialization itself fails, which for a JSON value
/// built from strings cannot happen — the `expect` names the invariant.
#[must_use]
pub fn render_list_json(document: &ListDocument) -> String {
    let value = serde_json::json!({
        "project": {
            "name": document.project_name,
            "targets": document.targets,
            "configurations": document.configurations,
            "schemes": document.schemes,
        },
    });
    serde_json::to_string_pretty(&value).expect("the list document serializes")
}

/// The `-showBuildSettings` document: one resolved settings map per
/// target (the settings-oracle shape — string-valued, fully expanded,
/// undefined keys absent), keyed by target name, plus the action word the
/// header carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SettingsDocument {
    /// The action word the header names (`build` by default).
    pub action: String,
    /// The `(target, buildSettings)` pairs in print order.
    pub targets: Vec<(String, BTreeMap<String, String>)>,
}

/// Renders the `-showBuildSettings` text surface: per target, the
/// recorded `Build settings for action … and target …` header and the
/// sorted `    KEY = VALUE` lines.
#[must_use]
pub fn render_settings_text(document: &SettingsDocument) -> String {
    let mut out = String::new();
    for (target, settings) in &document.targets {
        if !out.is_empty() {
            out.push('\n');
        }
        let _ = writeln!(
            out,
            "Build settings for action {} and target {target}:",
            document.action
        );
        for (key, value) in settings {
            let _ = writeln!(out, "    {key} = {value}");
        }
    }
    out
}

/// Renders the `-showBuildSettings -json` surface: the recorded
/// array-of-targets shape — one object per target carrying `action`,
/// `target` and the flattened string-valued `buildSettings` map (A4: the
/// map is exactly the settings oracle's resolution).
///
/// # Panics
///
/// Panics only if the serialization itself fails, which for a JSON value
/// built from strings cannot happen — the `expect` names the invariant.
#[must_use]
pub fn render_settings_json(document: &SettingsDocument) -> String {
    let entries: Vec<serde_json::Value> = document
        .targets
        .iter()
        .map(|(target, settings)| {
            serde_json::json!({
                "action": document.action,
                "target": target,
                "buildSettings": settings,
            })
        })
        .collect();
    serde_json::to_string_pretty(&serde_json::Value::Array(entries))
        .expect("the settings document serializes")
}
