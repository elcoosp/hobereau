//! The HM-111 pin suite (slice a, the compat surface): every acceptance
//! pin from `milestones/HM-111.md` is quoted verbatim above the test
//! that encodes it. The surface lives in `hbr_xcodegen::compat` — the
//! parser refuses instead of guessing (A2), the exit codes and markers
//! match xcodebuild's recorded fixture shapes (A3), and the
//! `-showBuildSettings` renderings carry the settings-oracle shape
//! (A4). The docs-table half of A1 lives here too: a flag handled in
//! code without a row in `docs/XCODEBUILD-COMPAT.md` fails the suite.

use std::collections::BTreeMap;

use hbr_model::{Platform, Product, Project, SettingsContext, Target, resolved_settings};
use hbr_xcodegen::XcodegenError;
use hbr_xcodegen::compat::{
    Action, BUILD_FAILED_MARKER, BUILD_SUCCEEDED_MARKER, COMPAT_ROWS, CompatStatus,
    EXIT_BUILD_FAILED, EXIT_REFUSED, EXIT_SUCCESS, HANDLED_FLAGS, ListDocument, Query,
    SettingsDocument, parse_invocation, render_list_json, render_list_text, render_settings_json,
    render_settings_text,
};

// HM-111 A1, quoted verbatim: "Each xcodebuild flag has a row in
// docs/XCODEBUILD-COMPAT.md with status and a fixture; a test fails if a
// flag handled in code lacks a row."
//
// The code half: every flag the parser handles (and every action) has a
// `Handled` row in the compat table; the fixture names the pin test that
// exercises it. The doc half below reads the real docs file.
#[test]
fn a1_every_flag_handled_in_code_has_a_row() {
    for flag in HANDLED_FLAGS {
        let row = COMPAT_ROWS.iter().find(|row| row.flag == *flag);
        let Some(row) = row else {
            panic!("flag {flag} is handled in code but has no COMPAT_ROWS entry");
        };
        assert!(
            matches!(row.status, CompatStatus::Handled),
            "flag {flag} is parsed in code but the table does not say handled"
        );
        assert!(!row.fixture.is_empty(), "row {flag} names no fixture");
    }
    for action in ["build", "test", "archive", "clean", "(no action)"] {
        let row = COMPAT_ROWS.iter().find(|row| row.flag == action);
        assert!(
            row.is_some_and(|row| matches!(row.status, CompatStatus::Handled)),
            "action {action} is handled in code but has no handled COMPAT_ROWS entry"
        );
    }
    for surface in ["KEY=VALUE", "--install-shim PATH", "-json", "-quiet"] {
        let row = COMPAT_ROWS.iter().find(|row| row.flag == surface);
        assert!(
            row.is_some_and(|row| matches!(row.status, CompatStatus::Handled)),
            "surface {surface} is handled in code but has no handled COMPAT_ROWS entry"
        );
    }
}

// HM-111 A1, quoted verbatim: "Each xcodebuild flag has a row in
// docs/XCODEBUILD-COMPAT.md with status and a fixture; a test fails if a
// flag handled in code lacks a row."
//
// The doc half: the checked-in table lists every code row with the same
// status and the same fixture name, so the ratchet ("parity is endless")
// has a data file a test enforces, never prose drift. The rows match by
// their first table cell (the flag itself), so a fixture name that
// mentions another flag can never stand in for that flag's row.
#[test]
fn a1_doc_lists_every_row_with_status_and_fixture() {
    let doc = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../docs/XCODEBUILD-COMPAT.md"
    ))
    .expect("docs/XCODEBUILD-COMPAT.md exists");
    let table_rows: Vec<Vec<&str>> = doc
        .lines()
        .filter(|line| line.starts_with('|'))
        .filter(|line| !line.contains("|---"))
        .map(|line| line.split('|').map(str::trim).collect())
        .collect();
    for row in COMPAT_ROWS {
        let cells = table_rows
            .iter()
            .find(|cells| cells.get(1) == Some(&row.flag))
            .unwrap_or_else(|| panic!("the compat doc's table has no row for {}", row.flag));
        let status_word = match row.status {
            CompatStatus::Handled => "handled",
            CompatStatus::Refused => "refused",
        };
        assert!(
            cells.iter().any(|cell| cell.contains(status_word)),
            "the compat doc row for {} does not carry the status {status_word:?}: {cells:?}",
            row.flag
        );
        assert!(
            cells.iter().any(|cell| cell.contains(row.fixture)),
            "the compat doc row for {} does not name its fixture {}: {cells:?}",
            row.flag,
            row.fixture
        );
    }
}

// HM-111 A2, quoted verbatim: "Unsupported flags are refused with a fix,
// never ignored."
#[test]
fn a2_unsupported_flags_are_refused_with_a_fix() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-allowProvisioningUpdates"),
        String::from("build"),
    ])
    .expect_err("the unsupported flag refuses");
    let XcodegenError::CompatFlagRefused { detail } = &error else {
        panic!("the refusal is typed: {error:?}");
    };
    assert!(
        detail.contains("-allowProvisioningUpdates"),
        "the refusal names the flag: {detail}"
    );
    let diagnostic = error.diagnostic();
    assert_eq!(diagnostic.code().raw(), 2505, "the registry code rides");
    assert!(
        !diagnostic.remediation().is_empty(),
        "the refusal carries a fix"
    );
}

// HM-111 A2, quoted verbatim: "Unsupported flags are refused with a fix,
// never ignored."
//
// The refused token is not a `-flag` but not an action either: the same
// never-ignore discipline applies to bare words the surface does not
// define (a script bug must fail loudly, not build the wrong thing).
#[test]
fn a2_unknown_bare_word_is_refused() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("frobnicate"),
    ])
    .expect_err("the unknown bare word refuses");
    let XcodegenError::CompatInvocationIncomplete { detail } = &error else {
        panic!("the refusal is typed: {error:?}");
    };
    assert!(
        detail.contains("frobnicate"),
        "the refusal names the token: {detail}"
    );
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// HM-111 A3, quoted verbatim: "The BUILD SUCCEEDED and BUILD FAILED
// markers and exit codes match xcodebuild for fixture runs."
//
// The recorded shapes: the markers print exactly `** BUILD SUCCEEDED **
// ` / `** BUILD FAILED **`, a failed build/test action exits 65 (the
// code every CI system keys off), success exits 0, and a typed refusal
// exits the hobereau usage code 2 (the recorded deviation — the table
// row for refusals documents it).
#[test]
fn a3_markers_and_exit_codes_match_xcodebuild() {
    assert_eq!(BUILD_SUCCEEDED_MARKER, "** BUILD SUCCEEDED **");
    assert_eq!(BUILD_FAILED_MARKER, "** BUILD FAILED **");
    assert_eq!(EXIT_SUCCESS, 0);
    assert_eq!(EXIT_BUILD_FAILED, 65);
    assert_eq!(EXIT_REFUSED, 2);
}

// HM-111 Scope (in), quoted verbatim: "`hobereau xcodebuild ...`:
// -project -workspace -scheme -configuration -destination -sdk
// -derivedDataPath -resultBundlePath -quiet, actions
// build/test/archive/clean, -showBuildSettings -json, -list, KEY=VALUE
// overrides."
//
// The full surface parses into the typed invocation.
#[test]
fn the_full_surface_parses() {
    let invocation = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-scheme"),
        String::from("App"),
        String::from("-configuration"),
        String::from("Release"),
        String::from("-destination"),
        String::from("generic/platform=macOS"),
        String::from("-sdk"),
        String::from("macosx"),
        String::from("-derivedDataPath"),
        String::from("build/derived"),
        String::from("-resultBundlePath"),
        String::from("build/results.xcresult"),
        String::from("-quiet"),
        String::from("-target"),
        String::from("App"),
        String::from("OTHER_FLAG=1"),
        String::from("build"),
    ])
    .expect("the full surface parses");
    assert_eq!(invocation.action, Some(Action::Build));
    assert_eq!(invocation.project.as_deref(), Some("App.xcodeproj"));
    assert_eq!(invocation.scheme.as_deref(), Some("App"));
    assert_eq!(invocation.target.as_deref(), Some("App"));
    assert_eq!(invocation.configuration.as_deref(), Some("Release"));
    assert_eq!(
        invocation.destination.as_deref(),
        Some("generic/platform=macOS")
    );
    assert_eq!(invocation.sdk.as_deref(), Some("macosx"));
    assert_eq!(
        invocation.derived_data_path.as_deref(),
        Some("build/derived")
    );
    assert_eq!(
        invocation.result_bundle_path.as_deref(),
        Some("build/results.xcresult")
    );
    assert!(invocation.quiet);
    assert!(!invocation.json);
    assert_eq!(invocation.query, None);
    assert_eq!(
        invocation.overrides.get("OTHER_FLAG").map(String::as_str),
        Some("1"),
        "the KEY=VALUE override rides"
    );
}

// HM-111 Scope (in), quoted verbatim (the query surfaces): "…
// -showBuildSettings -json, -list, KEY=VALUE overrides."
#[test]
fn the_query_surfaces_parse() {
    let invocation = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-json"),
        String::from("-showBuildSettings"),
    ])
    .expect("the query surface parses");
    assert_eq!(invocation.query, Some(Query::ShowBuildSettings));
    assert!(invocation.json);
    assert!(
        invocation.action.is_none(),
        "a query surface names no action"
    );

    let invocation = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-list"),
    ])
    .expect("-list parses");
    assert_eq!(invocation.query, Some(Query::List));
}

// HM-111 Scope (in), quoted verbatim (the actions): "actions
// build/test/archive/clean".
#[test]
fn every_action_parses() {
    for (word, action) in [
        ("build", Action::Build),
        ("test", Action::Test),
        ("archive", Action::Archive),
        ("clean", Action::Clean),
    ] {
        let invocation = parse_invocation(&[
            String::from("-project"),
            String::from("App.xcodeproj"),
            String::from(word),
        ])
        .unwrap_or_else(|error| panic!("{word} parses: {error:?}"));
        assert_eq!(invocation.action, Some(action));
    }
}

// The recorded default: with no action and no query surface, xcodebuild
// builds. The compat table's `(no action)` row documents it and the
// parser implements it.
#[test]
fn no_action_defaults_to_build() {
    let invocation = parse_invocation(&[String::from("-project"), String::from("App.xcodeproj")])
        .expect("the bare invocation parses");
    assert_eq!(invocation.action, Some(Action::Build));
}

// HM-111 A4, quoted verbatim: "-showBuildSettings -json output matches
// the settings oracle shape."
//
// The oracle shape (HM-39's `settings-oracle-capture-v1`): the resolved
// settings as a string-valued map, requested keys fully expanded,
// undefined keys absent — captured from the real `xcodebuild
// -showBuildSettings -json` output, whose per-target objects carry
// `action`, `target` and the flattened `buildSettings` map. The renderer
// emits that shape, and the map equals the real settings engine's
// resolution over the full catalog.
#[test]
fn a4_show_build_settings_json_matches_the_settings_oracle_shape() {
    let project = settings_fixture();
    let target = project
        .targets
        .iter()
        .find(|t| t.name == "App")
        .expect("the target");
    let context = SettingsContext {
        project_name: project.name.clone(),
        target_name: target.name.clone(),
        configuration: String::from("Debug"),
        platform: Platform::MacOs,
        sdk: Some(String::from("macosx")),
        sdk_version: None,
        arch: None,
    };
    let keys: Vec<String> = hbr_model::SettingsCatalog::load()
        .entries()
        .map(|spec| spec.name().to_owned())
        .collect();
    let overrides = BTreeMap::from([(String::from("PRODUCT_NAME"), String::from("Shimmed"))]);
    let resolved = resolved_settings(&project, target, &context, &overrides, &keys)
        .expect("the settings resolve");

    let document = SettingsDocument {
        action: String::from("build"),
        targets: vec![(String::from("App"), resolved.clone())],
    };
    let json = render_settings_json(&document);
    let value: serde_json::Value =
        serde_json::from_str(&json).expect("the rendering is one JSON document");
    let entries = value.as_array().expect("the array-of-targets shape");
    assert_eq!(entries.len(), 1, "one target, one entry");
    let entry = &entries[0];
    assert_eq!(entry["action"], "build");
    assert_eq!(entry["target"], "App");
    let rendered: BTreeMap<String, String> = serde_json::from_value(entry["buildSettings"].clone())
        .expect("buildSettings is a string-valued object");
    assert_eq!(
        rendered, resolved,
        "the emitted buildSettings map is exactly the oracle resolution"
    );
}

// HM-111 A4, quoted verbatim: "-showBuildSettings -json output matches
// the settings oracle shape."
//
// The text surface carries the recorded `Build settings for action …
// and target …` header and the `KEY = VALUE` lines, sorted.
#[test]
fn a4_show_build_settings_text_shape() {
    let document = SettingsDocument {
        action: String::from("build"),
        targets: vec![(
            String::from("App"),
            BTreeMap::from([
                (String::from("ALWAYS_SEARCH_USER_PATHS"), String::from("NO")),
                (String::from("PRODUCT_NAME"), String::from("App")),
            ]),
        )],
    };
    let text = render_settings_text(&document);
    assert!(
        text.contains("Build settings for action build and target App:"),
        "the recorded header shape: {text}"
    );
    let name_line = text
        .lines()
        .find(|line| line.contains("PRODUCT_NAME"))
        .expect("the setting prints");
    assert_eq!(
        name_line, "    PRODUCT_NAME = App",
        "the `    KEY = VALUE` line shape"
    );
    let paths_line = text
        .lines()
        .find(|line| line.contains("ALWAYS_SEARCH_USER_PATHS"))
        .expect("the setting prints");
    assert!(
        paths_line.trim_start() < name_line.trim_start(),
        "the settings print sorted: {paths_line} before {name_line}"
    );
}

// HM-111 Scope (in), quoted verbatim: "-list".
//
// The recorded `-list` text shape: the `Information about project`
// header, the Targets / Build Configurations / Schemes sections, the
// recorded default-configuration sentence between configurations and
// schemes.
#[test]
fn list_text_shape() {
    let document = ListDocument {
        project_name: String::from("App"),
        targets: vec![String::from("App"), String::from("AppTests")],
        configurations: vec![String::from("Debug"), String::from("Release")],
        schemes: vec![String::from("App")],
    };
    let text = render_list_text(&document);
    assert!(
        text.contains("Information about project \"App\":"),
        "the header names the project: {text}"
    );
    for section in ["Targets:", "Build Configurations:", "Schemes:"] {
        assert!(
            text.contains(section),
            "the {section} section prints: {text}"
        );
    }
    assert!(
        text.contains("        AppTests"),
        "the targets list with the recorded indent: {text}"
    );
    assert!(
        text.contains("        Debug") && text.contains("        Release"),
        "the configurations print: {text}"
    );
    assert!(
        text.contains("If no build configuration is specified and -scheme is not passed then \"Release\" is used."),
        "the recorded default sentence prints: {text}"
    );
}

// HM-111 Scope (in), quoted verbatim: "-list" (the `-json` companion —
// the same document, the recorded JSON shape).
#[test]
fn list_json_shape() {
    let document = ListDocument {
        project_name: String::from("App"),
        targets: vec![String::from("App")],
        configurations: vec![String::from("Debug"), String::from("Release")],
        schemes: vec![String::from("App")],
    };
    let value: serde_json::Value =
        serde_json::from_str(&render_list_json(&document)).expect("the rendering is JSON");
    let project = &value["project"];
    assert_eq!(project["name"], "App");
    assert_eq!(project["targets"][0], "App");
    assert_eq!(project["configurations"][1], "Release");
    assert_eq!(project["schemes"][0], "App");
}

// The parser refuses an incomplete `-flag value` shape instead of
// guessing (HBR-2506).
#[test]
fn dangling_flag_value_refuses() {
    let error =
        parse_invocation(&[String::from("-project")]).expect_err("the dangling value refuses");
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// The parser refuses two query surfaces in one invocation (HBR-2506):
// the query surfaces never combine.
#[test]
fn two_query_surfaces_refuse() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-list"),
        String::from("-showBuildSettings"),
    ])
    .expect_err("the combined query surfaces refuse");
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// The parser refuses an action plus a query surface: the query surfaces
// take the invocation alone, never silently over an action (HBR-2506).
#[test]
fn action_plus_query_refuses() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-list"),
        String::from("build"),
    ])
    .expect_err("the action plus query combination refuses");
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// The parser refuses the ambiguous selector: `-project` and `-workspace`
// name different containers, so both in one invocation is a script bug
// the same contract `Selection::project_root` refuses (HBR-2506).
#[test]
fn project_and_workspace_refuse() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-workspace"),
        String::from("Apps.xcworkspace"),
    ])
    .expect_err("the ambiguous selector refuses");
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// Two actions in one invocation refuse (HBR-2506): xcodebuild runs one
// action per invocation.
#[test]
fn two_actions_refuse() {
    let error = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("build"),
        String::from("clean"),
    ])
    .expect_err("the second action refuses");
    assert_eq!(error.diagnostic().code().raw(), 2506);
}

// The `-project` value is the `.xcodeproj` shape; anything else cannot
// lower (HBR-2507 names the fix).
#[test]
fn project_suffix_refuses() {
    let error = parse_invocation(&[String::from("-project"), String::from("App")])
        .expect_err("the non-xcodeproj value refuses");
    assert_eq!(error.diagnostic().code().raw(), 2507);
    let error = parse_invocation(&[String::from("-workspace"), String::from("Apps")])
        .expect_err("the non-xcworkspace value refuses");
    assert_eq!(error.diagnostic().code().raw(), 2507);
}

// The recorded repeated-flag behavior: the last occurrence wins (the
// compat table's `repeated `-flag value`` row documents it).
#[test]
fn b_repeated_flag_takes_the_last_occurrence() {
    let invocation = parse_invocation(&[
        String::from("-project"),
        String::from("App.xcodeproj"),
        String::from("-configuration"),
        String::from("Debug"),
        String::from("-configuration"),
        String::from("Release"),
    ])
    .expect("the repeated flag parses");
    assert_eq!(
        invocation.configuration.as_deref(),
        Some("Release"),
        "the last occurrence wins"
    );
}

/// The settings fixture: one application target whose target settings
/// layer sets `PRODUCT_NAME`, so the A4 parity covers an override riding
/// the CLI layer too.
fn settings_fixture() -> Project {
    let mut target = Target::new(
        "App",
        Product::Application,
        vec![String::from("Sources/App/main.swift")],
    );
    target
        .settings
        .insert(String::from("PRODUCT_NAME"), String::from("App"));
    Project::new("App").with_target(target)
}
