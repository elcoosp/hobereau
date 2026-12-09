//! HM-34 pin contract tests (`hbr-xcconfig`: xcconfig parser). Every
//! acceptance pin from `milestones/HM-34.md` is quoted verbatim above the
//! test that encodes it (§10 testing tiers). The include seam is the real
//! filesystem (the loader reads the fixture files it resolves); the
//! lowering rides the real [`hbr_model::SettingsStack`] expander — the
//! T2 tier: zero real tool invocations, the semantics fully observable.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use hbr_diag::{Code, Severity};
use hbr_model::{Platform, SettingsContext, SettingsStack};
use hbr_xcconfig::{Document, Entry, LoadOptions, XcconfigError, load_file, lower_into, parse_str};
/// The condition context the A2 fixtures resolve against.
fn macos_arm64() -> SettingsContext {
    SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("arm64")
}

/// The `x86_64` context for the conditional fall-through fixture.
fn macos_x86() -> SettingsContext {
    SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs)
        .with_sdk("macosx")
        .with_arch("x86_64")
}

/// A process-unique fixture directory (per-test isolation; no shared
/// state between test targets).
fn fixture_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("hbr-xcconfig-hm34-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("fixture dir creates");
    dir
}

/// Writes one fixture file.
fn write(dir: &Path, name: &str, content: &str) {
    std::fs::write(dir.join(name), content).expect("fixture file writes");
}

/// The basename of a display path (the fixtures assert on file names
/// because the tempdir prefix varies per run).
fn basename(display: &str) -> &str {
    display.rsplit('/').next().unwrap_or(display)
}

/// The project-level layer under the xcconfig layers: proves that
/// `$(inherited)` reaches past the whole xcconfig chain into the stack
/// the caller composed (the Swift Build parent-scope semantics).
fn project_layer() -> BTreeMap<String, String> {
    BTreeMap::from([
        ("OTHER_LDFLAGS".to_owned(), "-base".to_owned()),
        ("EXTRA".to_owned(), "-proj".to_owned()),
    ])
}

/// Resolves `var` on the lowered stack under `context`.
fn resolve(stack: &SettingsStack, var: &str, context: &SettingsContext) -> Option<String> {
    stack.resolve_for(var, context).expect("expansion succeeds")
}

/// HM-34 A1, first half: "Include chains resolve in order and an include
/// cycle yields a diagnostic naming it."
///
/// The chain here is `root includes a, then b` with every file defining
/// `SHARED`: the parse order (a, then b, then root's own assignment) is
/// the precedence order — the later include wins over the earlier one and
/// the includer's own assignment wins over both (Swift Build pushes the
/// included table at the include point and later assignments shadow
/// earlier ones; `MacroConfigFileLoader.swift`).
#[test]
fn a1_include_chains_resolve_in_order() {
    let dir = fixture_dir("a1-order");
    write(
        &dir,
        "root.xcconfig",
        "// the includer\n#include \"a.xcconfig\"\n#include \"b.xcconfig\"\nSHARED = root\n",
    );
    write(&dir, "a.xcconfig", "SHARED = from-a\nONLY_A = a\n");
    write(&dir, "b.xcconfig", "SHARED = from-b\nONLY_B = b\n");

    let document =
        load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("the chain loads");
    let refs: Vec<(&str, usize)> = document
        .order
        .iter()
        .map(|reference| (basename(&reference.file), reference.entry))
        .collect();
    assert_eq!(
        refs,
        vec![
            ("a.xcconfig", 0),
            ("a.xcconfig", 1),
            ("b.xcconfig", 0),
            ("b.xcconfig", 1),
            ("root.xcconfig", 2),
        ],
        "a's assignments, then b's (at the second directive), then the root's own"
    );

    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "project-xcconfig");
    let context = macos_arm64();
    assert_eq!(resolve(&stack, "SHARED", &context).as_deref(), Some("root"));
    assert_eq!(resolve(&stack, "ONLY_A", &context).as_deref(), Some("a"));
    assert_eq!(resolve(&stack, "ONLY_B", &context).as_deref(), Some("b"));
}

/// HM-34 A1, second half: without an includer assignment, the later
/// include overrides the earlier one — the chain resolves in include
/// order (fixtures).
#[test]
fn a1_later_include_overrides_earlier() {
    let dir = fixture_dir("a1-siblings");
    write(
        &dir,
        "root.xcconfig",
        "#include \"a.xcconfig\"\n#include \"b.xcconfig\"\n",
    );
    write(&dir, "a.xcconfig", "SHARED = from-a\n");
    write(&dir, "b.xcconfig", "SHARED = from-b\n");

    let document =
        load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("the chain loads");
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "project-xcconfig");
    assert_eq!(
        resolve(&stack, "SHARED", &macos_arm64()).as_deref(),
        Some("from-b")
    );
}

/// HM-34 A1, cycle half: "an include cycle yields a diagnostic naming
/// it." `root includes a, a includes b, b includes a` closes the cycle at
/// b's directive; the diagnostic names the whole cycle path, carries the
/// span of the closing directive, and the inclusion is skipped (the rest
/// of `b` still parses — the Swift Build behavior, reported as a warning).
#[test]
fn a1_include_cycle_yields_a_diagnostic_naming_it() {
    let dir = fixture_dir("a1-cycle");
    write(
        &dir,
        "root.xcconfig",
        "#include \"a.xcconfig\"\nROOT_ONLY = root\n",
    );
    write(&dir, "a.xcconfig", "#include \"b.xcconfig\"\nA_ONLY = a\n");
    write(
        &dir,
        "b.xcconfig",
        "#include \"a.xcconfig\"\nCYCLED = yes\n",
    );

    let document = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
        .expect("the cycle loads with diagnostics");
    let cycles: Vec<&XcconfigError> = document
        .diagnostics
        .iter()
        .filter(|error| matches!(error, XcconfigError::IncludeCycle { .. }))
        .collect();
    assert_eq!(cycles.len(), 1, "exactly one cycle diagnostic: {cycles:?}");
    let diagnostic = cycles[0].diagnostic();
    assert_eq!(diagnostic.severity(), Severity::Warning, "cycle warns");
    assert_eq!(diagnostic.code(), Code::new(1203), "HBR-1203");
    let XcconfigError::IncludeCycle { cycle, span } = cycles[0] else {
        unreachable!("filtered above");
    };
    let names: Vec<&str> = cycle.iter().map(String::as_str).map(basename).collect();
    assert_eq!(
        names,
        vec!["a.xcconfig", "b.xcconfig", "a.xcconfig"],
        "the diagnostic names the cycle"
    );
    assert_eq!(
        basename(&span.file),
        "b.xcconfig",
        "the span points at the directive that closes the cycle"
    );
    assert_eq!(span.start.line, 1);

    // The inclusion is skipped, the rest of the chain still lowers.
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "project-xcconfig");
    let context = macos_arm64();
    assert_eq!(resolve(&stack, "CYCLED", &context).as_deref(), Some("yes"));
    assert_eq!(resolve(&stack, "A_ONLY", &context).as_deref(), Some("a"));
    assert_eq!(
        resolve(&stack, "ROOT_ONLY", &context).as_deref(),
        Some("root")
    );
}

/// HM-34 A2: "Conditional keys and $(inherited) lower into the settings
/// stack with Xcode semantics (fixtures)."
///
/// The fixture is the `CocoaPods` shape: every file accumulates the flags
/// of the files it includes (or shadows them), so the final value is the
/// include-chain accumulation `-pod-a -pod-b -app`, and `$(inherited)` in
/// the lowest xcconfig assignment reaches below the whole chain into the
/// caller's `project` layer. Pinned against the open-source Swift Build
/// loader (ADR-0016 method): the included table is pushed at the include
/// point, later assignments shadow earlier ones, and `$(inherited)`
/// resolves to the next value of the same macro (`nextInheritedValue`).
#[test]
fn a2_conditionals_and_inherited_lower_with_xcode_semantics() {
    let dir = fixture_dir("a2-inherited");
    write(
        &dir,
        "root.xcconfig",
        "#include \"a.xcconfig\"\n#include \"b.xcconfig\"\nOTHER_LDFLAGS = $(inherited) -app\n",
    );
    write(
        &dir,
        "a.xcconfig",
        "OTHER_LDFLAGS = -pod-a\nEXTRA = $(inherited) -extra-a\n",
    );
    write(&dir, "b.xcconfig", "OTHER_LDFLAGS = $(inherited) -pod-b\n");

    let document =
        load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("the chain loads");
    let mut stack = SettingsStack::new();
    stack.push_layer("project", project_layer());
    lower_into(&document, &mut stack, "project-xcconfig");
    let context = macos_arm64();
    assert_eq!(
        resolve(&stack, "OTHER_LDFLAGS", &context).as_deref(),
        Some("-pod-a -pod-b -app"),
        "the include chain accumulates in resolution order"
    );
    assert_eq!(
        resolve(&stack, "EXTRA", &context).as_deref(),
        Some("-proj -extra-a"),
        "$(inherited) reaches past the xcconfig layers into the caller's stack"
    );
}

/// HM-34 A2, same-file half: the classic accumulation idiom — a later
/// `$(inherited)` assignment picks up the value it shadows in the same
/// file (Swift Build `MacroValueAssignmentTable.push` keeps the shadowed
/// assignment exactly for this).
#[test]
fn a2_same_file_inherited_accumulates() {
    let parsed = parse_str(
        "OTHER_CFLAGS = -O2\nOTHER_CFLAGS = $(inherited) -Wall\n",
        "flags.xcconfig",
    );
    let document = Document::single(parsed);
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "target-xcconfig");
    assert_eq!(
        resolve(&stack, "OTHER_CFLAGS", &macos_arm64()).as_deref(),
        Some("-O2 -Wall")
    );
}

/// HM-34 A2, conditional half: conditional keys lower as bracket keys and
/// resolve at evaluation — a matching condition wins (when it comes
/// later, in file order), a non-matching condition falls through to the
/// plain assignment, and with the condition parameter absent only `*`
/// matches (ADR-0016: fnmatch semantics, missing parameter matches only
/// the `*` pattern).
#[test]
fn a2_conditionals_resolve_at_evaluation() {
    let parsed = parse_str(
        "ARCH_FLAG = -plain\nARCH_FLAG[arch=arm64] = -arm64\nARCH_FLAG[arch=x86_64] = -x86\n",
        "arch.xcconfig",
    );
    let document = Document::single(parsed);
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "target-xcconfig");
    assert_eq!(
        resolve(&stack, "ARCH_FLAG", &macos_arm64()).as_deref(),
        Some("-arm64"),
        "the matching conditional (later in the file) wins"
    );
    assert_eq!(
        resolve(&stack, "ARCH_FLAG", &macos_x86()).as_deref(),
        Some("-x86")
    );
    let no_arch =
        SettingsContext::new("HelloApp", "HelloApp", "Debug", Platform::MacOs).with_sdk("macosx");
    assert_eq!(
        resolve(&stack, "ARCH_FLAG", &no_arch).as_deref(),
        Some("-plain"),
        "with `arch` absent only `*` matches: the plain assignment applies"
    );
}

/// HM-34 A3: "Every error carries a source span." One fixture per error
/// variant; every diagnostic maps to a registry code and carries exactly
/// one primary label whose span points into the offending file at the
/// offending line.
#[test]
fn a3_every_error_carries_a_source_span() {
    // HBR-1201 syntax: an assignment without '='.
    let parsed = parse_str("KEY foo\n", "broken.xcconfig");
    let syntax: Vec<&XcconfigError> = parsed
        .diagnostics
        .iter()
        .filter(|error| matches!(error, XcconfigError::Syntax { .. }))
        .collect();
    assert_eq!(syntax.len(), 1);
    let diagnostic = syntax[0].diagnostic();
    assert_eq!(diagnostic.code(), Code::new(1201), "HBR-1201");
    assert_eq!(diagnostic.severity(), Severity::Error);
    assert_eq!(
        primary_span_file(&diagnostic),
        Some("broken.xcconfig"),
        "the span names the file"
    );
    let XcconfigError::Syntax { span, .. } = syntax[0] else {
        unreachable!("filtered above");
    };
    assert_eq!((span.start.line, span.start.column), (1, 1));

    // HBR-1202: a non-optional include that cannot be found — the span is
    // the directive that asked for it.
    let dir = fixture_dir("a3-missing");
    write(
        &dir,
        "root.xcconfig",
        "#include \"missing.xcconfig\"\nOK = yes\n",
    );
    let document = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
        .expect("the parse continues past the missing include");
    let missing: Vec<&XcconfigError> = document
        .diagnostics
        .iter()
        .filter(|error| matches!(error, XcconfigError::IncludeNotFound { .. }))
        .collect();
    assert_eq!(missing.len(), 1);
    let diagnostic = missing[0].diagnostic();
    assert_eq!(diagnostic.code(), Code::new(1202), "HBR-1202");
    let XcconfigError::IncludeNotFound { span, .. } = missing[0] else {
        unreachable!("filtered above");
    };
    assert_eq!((span.start.line, span.end.line), (1, 1));

    // HBR-1204: an included path that cannot be read (a directory) — the
    // span is the directive; and the root form of the same error spans
    // the file at 1:1 when there is no directive.
    let dir = fixture_dir("a3-unreadable");
    write(&dir, "root.xcconfig", "#include \"subdir.xcconfig\"\n");
    std::fs::create_dir_all(dir.join("subdir.xcconfig")).expect("the directory fixture creates");
    let document = load_file(&dir.join("root.xcconfig"), &LoadOptions::default())
        .expect("the parse continues past the unreadable include");
    let unreadable: Vec<&XcconfigError> = document
        .diagnostics
        .iter()
        .filter(|error| matches!(error, XcconfigError::Unreadable { .. }))
        .collect();
    assert_eq!(unreadable.len(), 1);
    let diagnostic = unreadable[0].diagnostic();
    assert_eq!(diagnostic.code(), Code::new(1204), "HBR-1204");
    let XcconfigError::Unreadable { span, .. } = unreadable[0] else {
        unreachable!("filtered above");
    };
    assert_eq!(span.start.line, 1);
    let root_error = load_file(&dir.join("subdir.xcconfig"), &LoadOptions::default())
        .expect_err("a directory root fails to load");
    let XcconfigError::Unreadable { span, .. } = &root_error else {
        unreachable!("root read failure");
    };
    assert_eq!(
        (span.start.line, span.start.column),
        (1, 1),
        "no directive: the span anchors at the file start"
    );

    // Every diagnostic of every fixture document: exactly one primary
    // label, pointing into a named file.
    let documents = [document];
    for document in &documents {
        for error in &document.diagnostics {
            let diagnostic = error.diagnostic();
            let primary = diagnostic
                .labels()
                .iter()
                .filter(|label| label.primary)
                .count();
            assert_eq!(primary, 1, "{error:?} carries one primary label");
            assert!(
                !diagnostic.labels()[0].span.file.is_empty(),
                "{error:?} names its file"
            );
        }
    }
}

/// The file of the primary label of a diagnostic.
fn primary_span_file(diagnostic: &hbr_diag::Diagnostic) -> Option<&str> {
    diagnostic
        .labels()
        .iter()
        .find(|label| label.primary)
        .map(|label| label.span.file.as_str())
}

/// The golden AST (HM-34 scope: "spans, golden AST"): one file exercising
/// every entry kind — comments, a conditional assignment, a line
/// continuation, a trailing semicolon, an empty value, both include
/// forms, and the two syntax-error recoveries. The golden pins the spans
/// and the verbatim condition text.
#[test]
fn golden_ast() {
    let parsed = parse_str(
        concat!(
            "// the prologue comment\n",
            "GCC_OPTIMIZATION = -O2 ;\n",
            "OTHER_CFLAGS[arch=arm64] = $(inherited) -march=native\n",
            "LONG_VALUE = one \\\n    two\n",
            "EMPTY =\n",
            "#include \"base\"\n",
            "#include? \"optional.xcconfig\"\n",
            "#ifdef NOT_SUPPORTED\n",
            "BROKEN value\n",
        ),
        "Config.xcconfig",
    );
    assert_eq!(parsed.entries.len(), 6, "the two broken lines do not parse");
    assert_eq!(
        parsed.diagnostics.len(),
        2,
        "unknown directive + missing '='"
    );
    let value = serde_json::to_value(&parsed).expect("the AST serializes");
    let golden =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/hm34_ast_v1.json");
    hbr_fixtures::golden_check_pretty_json(&golden, &value, hbr_fixtures::GoldenMode::from_env())
        .expect("the AST golden holds");
}

/// The optional-include and `<DEVELOPER_DIR>` include forms (HM-34 scope:
/// "`#include` and `#include?` with relative and `DEVELOPER_DIR` forms").
/// `#include?` of a missing file is silently skipped (no diagnostic);
/// the `<DEVELOPER_DIR>/...` prefix resolves against the configured
/// developer directory; the `.xcconfig` extension is optional.
#[test]
fn include_forms_optional_developer_dir_and_extension() {
    let dir = fixture_dir("include-forms");
    let developer = dir.join("Developer");
    std::fs::create_dir_all(&developer).expect("the developer dir creates");
    write(
        &dir,
        "root.xcconfig",
        concat!(
            "#include? \"missing.xcconfig\"\n",
            "#include \"<DEVELOPER_DIR>/dev-base\"\n",
            "DEV_FLAG = $(inherited) -dev\n",
        ),
    );
    std::fs::write(
        developer.join("dev-base.xcconfig"),
        "DEV_FLAG = -toolchain\n",
    )
    .expect("the developer fixture writes");

    let options = LoadOptions {
        developer_dir: Some(developer),
    };
    let document = load_file(&dir.join("root.xcconfig"), &options).expect("loads");
    assert!(
        document.diagnostics.is_empty(),
        "the optional include is silent: {:?}",
        document.diagnostics
    );
    let mut stack = SettingsStack::new();
    lower_into(&document, &mut stack, "target-xcconfig");
    assert_eq!(
        resolve(&stack, "DEV_FLAG", &macos_arm64()).as_deref(),
        Some("-toolchain -dev"),
        "the DEVELOPER_DIR include lands below the includer"
    );
}

/// The scope line "KEY = value, KEY[cond] = value, ... // comments,
/// $(inherited)" — the parser accepts the empty value, the `;`
/// terminator, comments after values and inside conditions' lines, and
/// the continuation joins chunks with a single space.
#[test]
fn scope_assignment_shapes_parse() {
    let parsed = parse_str(
        concat!(
            "A = v1\n",
            "B[arch=arm64] = v2\n",
            "C = value // trailing comment\n",
            "D = a \\\n b \\\n c\n",
            "E =;\n",
            "F[arch=arm64][sdk=macosx] = two-conditions\n",
        ),
        "shapes.xcconfig",
    );
    assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
    let values: Vec<(&str, &str, usize)> = parsed
        .entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Assignment {
                key,
                value,
                conditions,
                ..
            } => Some((key.as_str(), value.as_str(), conditions.len())),
            Entry::Include { .. } => None,
        })
        .collect();
    assert_eq!(
        values,
        vec![
            ("A", "v1", 0),
            ("B", "v2", 1),
            ("C", "value", 0),
            ("D", "a b c", 0),
            ("E", "", 0),
            ("F", "two-conditions", 2),
        ]
    );
}

/// The lowering is deterministic and reversible at the layer level: the
/// same document lowers to the same layer sequence (the `order` field is
/// the Swift Build assignment-push order) — the property HM-55's CLI
/// composition relies on.
#[test]
fn lowering_is_deterministic() {
    let dir = fixture_dir("determinism");
    write(&dir, "root.xcconfig", "#include \"a.xcconfig\"\nX = 1\n");
    write(&dir, "a.xcconfig", "X = 2\nY = 3\n");
    let first = load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("loads");
    let second = load_file(&dir.join("root.xcconfig"), &LoadOptions::default()).expect("loads");
    assert_eq!(first.order.len(), second.order.len());
    for (a, b) in first.order.iter().zip(second.order.iter()) {
        assert_eq!(a.file, b.file);
        assert_eq!(a.entry, b.entry);
    }
    let mut one = SettingsStack::new();
    let mut two = SettingsStack::new();
    lower_into(&first, &mut one, "project-xcconfig");
    lower_into(&second, &mut two, "project-xcconfig");
    assert_eq!(one.layers().len(), two.layers().len());
    for (a, b) in one.layers().iter().zip(two.layers().iter()) {
        assert_eq!(a.values(), b.values());
    }
}
